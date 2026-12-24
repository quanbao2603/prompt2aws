//! Integration tests for Wave S3-2 `IacRegistry` (OCP emitters/importers) and
//! canonical `AWS_RESOURCE_DESCRIPTORS` table.

use std::collections::{BTreeMap, BTreeSet};

use p2a_catalog::CatalogRegistry;
use p2a_iac::{
    by_cfn_type, by_tf_type, descriptor, generate_iac_bundle, generate_terraform_bundle,
    import_cloudformation_template, import_terraform_hcl, import_terraform_json,
    infer_terraform_resource_by_slug, AwsResourceKey, CdkTypeScriptEmitter, CloudFormationEmitter,
    CloudFormationImporter, IacBundle, IacEmitContext, IacError, IacFormatEmitter,
    IacFormatImporter, IacImportResult, IacProvenance, IacRegistry, IacSourceFile, IacSourceKind,
    IacTargetFormat, ResourceKindClass, TerraformBundle, TerraformHclEmitter, TerraformHclImporter,
    TerraformJsonImporter, AWS_RESOURCE_DESCRIPTORS, IAC_GENERATOR_VERSION,
};
use p2a_schema::{parse_yaml, ContainerKind};
use p2a_validator::ValidatorOptions;

const GOLDEN_AWS: &str = include_str!("../../../fixtures/schema/aws-workload-discovery.p2a.yaml");
const SERVERLESS_YAML: &str =
    include_str!("../../../fixtures/schema/serverless_incident_remediation.p2a.yaml");

fn must<T, E: std::fmt::Display>(res: Result<T, E>) -> T {
    match res {
        Ok(v) => v,
        Err(e) => {
            assert_eq!(format!("unexpected error: {e}"), "");
            unreachable!();
        }
    }
}

#[test]
fn iac_registry_builtin_emitters_match_direct_entrypoints_and_bundle_alias() {
    let reg = IacRegistry::builtin();
    assert_eq!(
        reg.supported_formats(),
        vec![
            IacTargetFormat::Terraform,
            IacTargetFormat::CloudFormation,
            IacTargetFormat::CdkTypeScript,
        ]
    );
    assert_eq!(
        reg.supported_sources(),
        vec![
            IacSourceKind::TerraformHcl,
            IacSourceKind::TerraformJson,
            IacSourceKind::CloudFormation,
        ]
    );

    let catalog = must(CatalogRegistry::from_embedded());
    for yaml in [GOLDEN_AWS, SERVERLESS_YAML] {
        let doc = must(parse_yaml(yaml));
        let ctx = IacEmitContext {
            doc: &doc,
            catalog: &catalog,
            page_id: None,
            validator_options: ValidatorOptions::default(),
            overrides: None,
        };
        for fmt in reg.supported_formats() {
            let via_registry: IacBundle = must(reg.emit(fmt, &ctx));
            let via_entrypoint: TerraformBundle = must(generate_iac_bundle(
                &doc,
                &catalog,
                None,
                fmt,
                ValidatorOptions::default(),
            ));
            assert_eq!(via_registry, via_entrypoint);
        }
        let tf_direct = must(generate_terraform_bundle(
            &doc,
            &catalog,
            None,
            ValidatorOptions::default(),
        ));
        let tf_reg = must(reg.emit(IacTargetFormat::Terraform, &ctx));
        assert_eq!(tf_direct, tf_reg);
    }
}

#[test]
fn iac_registry_importers_detect_and_parse_all_three_formats_without_misclassification() {
    let reg = IacRegistry::builtin();

    let hcl_files = [IacSourceFile::new(
        "main.tf",
        r#"
provider "aws" { region = "us-east-1" }
resource "aws_s3_bucket" "data" { bucket = "sample-data" }
"#,
    )];
    let detected_hcl = reg.detect_importer(&hcl_files);
    assert_eq!(
        detected_hcl.map(IacFormatImporter::source_kind),
        Some(IacSourceKind::TerraformHcl)
    );
    let hcl_res = must(reg.import_auto(&hcl_files));
    let mut map = BTreeMap::new();
    map.insert(hcl_files[0].path.clone(), hcl_files[0].content.clone());
    assert_eq!(hcl_res, import_terraform_hcl("main.tf", &map));
    assert!(
        !TerraformHclImporter.can_parse("template.yaml", "AWSTemplateFormatVersion: '2010-09-09'")
    );
    assert!(!TerraformHclImporter.can_parse("plan.json", r#"{"format_version":"1.2"}"#));

    let tf_json = r#"{
  "format_version": "1.2",
  "terraform_version": "1.8.0",
  "planned_values": {
    "root_module": {
      "resources": [
        { "address": "aws_s3_bucket.assets", "type": "aws_s3_bucket", "name": "assets", "values": { "bucket": "assets-b" } }
      ]
    }
  }
}"#;
    let tf_json_files = [IacSourceFile::new("plan.json", tf_json)];
    assert_eq!(
        reg.detect_importer(&tf_json_files)
            .map(IacFormatImporter::source_kind),
        Some(IacSourceKind::TerraformJson)
    );
    assert!(!CloudFormationImporter.can_parse("plan.json", tf_json));
    let json_res = must(reg.import_auto(&tf_json_files));
    assert_eq!(json_res, must(import_terraform_json("plan.json", tf_json)));

    let cfn_yaml = r#"AWSTemplateFormatVersion: '2010-09-09'
Resources:
  AssetsBucket:
    Type: AWS::S3::Bucket
    Properties:
      BucketName: cfn-assets
"#;
    let cfn_files = [IacSourceFile::new("template.yaml", cfn_yaml)];
    assert_eq!(
        reg.detect_importer(&cfn_files)
            .map(IacFormatImporter::source_kind),
        Some(IacSourceKind::CloudFormation)
    );
    assert!(!TerraformJsonImporter.can_parse("template.yaml", cfn_yaml));
    let cfn_res = must(reg.import_auto(&cfn_files));
    assert_eq!(
        cfn_res,
        must(import_cloudformation_template("template.yaml", cfn_yaml))
    );

    let cfn_json = r#"{ "Resources": { "Q": { "Type": "AWS::SQS::Queue" } } }"#;
    assert!(CloudFormationImporter.can_parse("stack.json", cfn_json));
    assert!(!TerraformJsonImporter.can_parse("stack.json", cfn_json));

    let empty_err = reg.import_auto(&[]).err().map(|e| e.code().to_string());
    assert_eq!(empty_err.as_deref(), Some("IAC_INVALID_INPUT"));
}

#[test]
fn iac_registry_supports_ocp_custom_emitter_and_importer_without_core_edits() {
    struct CustomMarkerEmitter;
    impl IacFormatEmitter for CustomMarkerEmitter {
        fn format(&self) -> IacTargetFormat {
            IacTargetFormat::CloudFormation
        }

        fn emit(&self, ctx: &IacEmitContext<'_>) -> Result<IacBundle, IacError> {
            let mut files = BTreeMap::new();
            files.insert(
                "custom-cfn.yaml".to_string(),
                "# custom plugin\n".to_string(),
            );
            Ok(IacBundle {
                provenance: IacProvenance {
                    generator_version: IAC_GENERATOR_VERSION.to_string(),
                    document_id: ctx.doc.meta.id.clone(),
                    document_revision: ctx.doc.document_revision,
                    page_id: ctx.page_id.unwrap_or("page_main").to_string(),
                    topology_fingerprint: "custom-fp".to_string(),
                    full_fingerprint: "custom-full".to_string(),
                    catalog_content_hash: ctx.catalog.catalog().content_hash.clone(),
                },
                files,
                mapped_resources: vec!["custom:Plugin".to_string()],
                unmapped_ids: Vec::new(),
                warnings: Vec::new(),
                requires_approval: true,
            })
        }
    }

    struct CustomMarkerImporter;
    impl IacFormatImporter for CustomMarkerImporter {
        fn source_kind(&self) -> IacSourceKind {
            IacSourceKind::TerraformHcl
        }

        fn can_parse(&self, path: &str, _content: &str) -> bool {
            path.ends_with(".custom.tf")
        }

        fn import(&self, files: &[IacSourceFile]) -> Result<IacImportResult, IacError> {
            let path = files.first().map(|f| f.path.as_str()).unwrap_or("custom");
            let mut preview = import_terraform_hcl(path, &BTreeMap::new());
            preview.source_kind = "custom_hcl_plugin".to_string();
            Ok(preview)
        }
    }

    let mut reg = IacRegistry::new();
    assert!(reg.supported_formats().is_empty());
    assert!(reg.supported_sources().is_empty());
    reg.register_emitter(TerraformHclEmitter)
        .register_emitter(CloudFormationEmitter)
        .register_emitter(CdkTypeScriptEmitter)
        .register_emitter(CustomMarkerEmitter)
        .register_importer(TerraformHclImporter)
        .register_importer(TerraformJsonImporter)
        .register_importer(CloudFormationImporter)
        .register_importer(CustomMarkerImporter);

    let catalog = must(CatalogRegistry::from_embedded());
    let doc = must(parse_yaml(GOLDEN_AWS));
    let ctx = IacEmitContext {
        doc: &doc,
        catalog: &catalog,
        page_id: None,
        validator_options: ValidatorOptions::default(),
        overrides: None,
    };
    let custom_out = must(reg.emit(IacTargetFormat::CloudFormation, &ctx));
    assert!(custom_out.files.contains_key("custom-cfn.yaml"));
    assert_eq!(custom_out.mapped_resources, vec!["custom:Plugin"]);

    let custom_in = [IacSourceFile::new("infra.custom.tf", "// custom")];
    let detected = reg.detect_importer(&custom_in);
    assert_eq!(
        detected.map(IacFormatImporter::source_kind),
        Some(IacSourceKind::TerraformHcl)
    );
    let imported = must(reg.import_auto(&custom_in));
    assert_eq!(imported.source_kind, "custom_hcl_plugin");
}

#[test]
fn aws_resource_descriptors_canonical_table_is_unique_and_bidirectional() {
    let mut keys = BTreeSet::new();
    let mut tf_types = BTreeSet::new();

    for desc in AWS_RESOURCE_DESCRIPTORS.iter() {
        assert!(
            keys.insert(desc.key),
            "duplicate AwsResourceKey: {:?}",
            desc.key
        );
        assert_eq!(descriptor(desc.key).key, desc.key);
        if !desc.tf_type.is_empty() {
            assert!(
                tf_types.insert(desc.tf_type),
                "duplicate primary tf_type: {}",
                desc.tf_type
            );
            assert_eq!(
                by_tf_type(desc.tf_type).map(|d| d.key),
                Some(desc.key),
                "by_tf_type roundtrip failed for {}",
                desc.tf_type
            );
            for alias in desc.tf_aliases {
                assert_eq!(by_tf_type(alias).map(|d| d.key), Some(desc.key));
            }
        }
        if let Some(cfn) = desc.cfn_type {
            let found = by_cfn_type(cfn);
            assert!(found.is_some(), "by_cfn_type missing for {cfn}");
        }
        if let Some(cdk) = desc.cdk_construct {
            assert!(!cdk.import_clause.is_empty());
            assert!(!cdk.construct_name.is_empty());
            assert!(!cdk.logical_suffix.is_empty());
        }
        if let Some(iam) = desc.iam_default_actions {
            if iam.cfn_starter_enabled {
                assert!(!iam.starter_actions.is_empty());
            }
        }
    }

    assert_eq!(
        by_tf_type("aws_alb").map(|d| d.key),
        Some(AwsResourceKey::LoadBalancer)
    );
    assert_eq!(
        by_cfn_type("AWS::ApiGateway::RestApi").map(|d| d.key),
        Some(AwsResourceKey::ApiGatewayV2Api)
    );
    assert!(matches!(
        descriptor(AwsResourceKey::Vpc).role,
        ResourceKindClass::Container(ContainerKind::Vpc)
    ));
    assert_eq!(
        infer_terraform_resource_by_slug("amazon-s3"),
        Some("aws_s3_bucket")
    );
    assert_eq!(
        infer_terraform_resource_by_slug("eventbridge-rule"),
        Some("aws_cloudwatch_event_rule")
    );
    assert_eq!(
        infer_terraform_resource_by_slug("amazon-eventbridge"),
        Some("aws_cloudwatch_event_bus")
    );
    assert_eq!(
        infer_terraform_resource_by_slug("lambda-permission"),
        Some("aws_lambda_permission")
    );
    assert_eq!(
        infer_terraform_resource_by_slug("amazon-cloudwatch-alarm"),
        Some("aws_cloudwatch_metric_alarm")
    );
    assert_eq!(
        infer_terraform_resource_by_slug("amazon-bedrock"),
        Some("aws_bedrock_custom_model")
    );
}
