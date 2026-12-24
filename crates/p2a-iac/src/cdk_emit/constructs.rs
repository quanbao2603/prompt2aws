use std::collections::BTreeSet;
use std::fmt::Write as _;

use p2a_schema::Node;

use crate::checks::redact_untrusted_text;
use crate::descriptors::{by_tf_type, descriptor, AwsResourceKey, CdkTemplateKind};

/// Emits a CDK TypeScript construct for `tf_type`. Returns `true` when a real construct was
/// mapped, or `false` when `tf_type` has no CDK mapping (emitting only a TODO comment, never
/// fabricating `WaitConditionHandle` or recording in `mapped_resources`).
pub(super) fn emit_cdk_node_construct(
    body: &mut String,
    node: &Node,
    tf_type: &str,
    var: &str,
    vpc_var: Option<&str>,
    imports: &mut BTreeSet<&'static str>,
    mapped_resources: &mut Vec<String>,
) -> bool {
    let lid = pascal_ident(&node.id, "Resource");
    if let Some(desc) = by_tf_type(tf_type) {
        if let Some(spec) = desc.cdk_construct {
            match spec.template {
                CdkTemplateKind::S3Bucket => {
                    imports.insert(spec.import_clause);
                    let _ = writeln!(
                        body,
                        "    const {var} = new {}(this, '{lid}', {{ blockPublicAccess: s3.BlockPublicAccess.BLOCK_ALL, encryption: s3.BucketEncryption.S3_MANAGED, enforceSSL: true }});",
                        spec.construct_name
                    );
                    mapped_resources.push(format!("cdk:{}.{}", spec.construct_name, node.id));
                    return true;
                }
                CdkTemplateKind::DynamoDbTable => {
                    imports.insert(spec.import_clause);
                    let _ = writeln!(
                        body,
                        "    const {var} = new {}(this, '{lid}', {{ partitionKey: {{ name: 'id', type: dynamodb.AttributeType.STRING }}, billingMode: dynamodb.BillingMode.PAY_PER_REQUEST, encryption: dynamodb.TableEncryption.AWS_MANAGED }});",
                        spec.construct_name
                    );
                    mapped_resources.push(format!("cdk:{}.{}", spec.construct_name, node.id));
                    return true;
                }
                CdkTemplateKind::LambdaFunction => {
                    imports.insert(spec.import_clause);
                    let vpc_prop = vpc_var.map(|v| format!(", vpc: {v}")).unwrap_or_default();
                    let _ = writeln!(
                        body,
                        "    const {var} = new {}(this, '{lid}', {{ runtime: lambda.Runtime.PROVIDED_AL2023, handler: 'bootstrap', code: lambda.Code.fromInline('handler'){vpc_prop} }});",
                        spec.construct_name
                    );
                    mapped_resources.push(format!("cdk:{}.{}", spec.construct_name, node.id));
                    return true;
                }
                CdkTemplateKind::ContainerWorkload if desc.key != AwsResourceKey::EksCluster => {
                    imports.insert(spec.import_clause);
                    let vpc_prop = vpc_var
                        .map(|v| format!(" {{ vpc: {v} }}"))
                        .unwrap_or_else(|| " {}".to_string());
                    let _ = writeln!(
                        body,
                        "    const {var} = new {}(this, '{lid}',{vpc_prop});",
                        spec.construct_name
                    );
                    mapped_resources.push(format!("cdk:{}.{}", spec.construct_name, node.id));
                    return true;
                }
                CdkTemplateKind::RdsDatabase => {
                    if let Some(v) = vpc_var {
                        imports.insert("aws_ec2 as ec2");
                        imports.insert(spec.import_clause);
                        let _ = writeln!(
                            body,
                            "    const {var} = new {}(this, '{lid}', {{ engine: rds.DatabaseInstanceEngine.postgres({{ version: rds.PostgresEngineVersion.VER_16 }}), vpc: {v}, vpcSubnets: {{ subnetType: ec2.SubnetType.PRIVATE_WITH_EGRESS }}, storageEncrypted: true, multiAz: true, publiclyAccessible: false }});",
                            spec.construct_name
                        );
                    } else {
                        let cfn_ty = descriptor(AwsResourceKey::DbInstance)
                            .cfn_type
                            .unwrap_or_default();
                        let _ = writeln!(
                            body,
                            "    const {var} = new cdk.CfnResource(this, '{lid}', {{ type: '{cfn_ty}' }});"
                        );
                    }
                    mapped_resources.push(format!("cdk:{}.{}", spec.construct_name, node.id));
                    return true;
                }
                CdkTemplateKind::LoadBalancer => {
                    if let Some(v) = vpc_var {
                        imports.insert(spec.import_clause);
                        let _ = writeln!(
                            body,
                            "    const {var} = new {}(this, '{lid}', {{ vpc: {v}, internetFacing: true }});",
                            spec.construct_name
                        );
                    } else {
                        let cfn_ty = desc.cfn_type.unwrap_or_default();
                        let _ = writeln!(
                            body,
                            "    const {var} = new cdk.CfnResource(this, '{lid}', {{ type: '{cfn_ty}' }});"
                        );
                    }
                    mapped_resources.push(format!("cdk:{}.{}", spec.construct_name, node.id));
                    return true;
                }
                CdkTemplateKind::SqsQueue => {
                    imports.insert(spec.import_clause);
                    let _ = writeln!(
                        body,
                        "    const {var} = new {}(this, '{lid}', {{ enforceSSL: true }});",
                        spec.construct_name
                    );
                    mapped_resources.push(format!("cdk:{}.{}", spec.construct_name, node.id));
                    return true;
                }
                CdkTemplateKind::SnsTopic => {
                    imports.insert(spec.import_clause);
                    let _ = writeln!(
                        body,
                        "    const {var} = new {}(this, '{lid}');",
                        spec.construct_name
                    );
                    mapped_resources.push(format!("cdk:{}.{}", spec.construct_name, node.id));
                    return true;
                }
                CdkTemplateKind::LogGroup => {
                    imports.insert(spec.import_clause);
                    let _ = writeln!(
                        body,
                        "    const {var} = new {}(this, '{lid}', {{ retention: logs.RetentionDays.ONE_MONTH }});",
                        spec.construct_name
                    );
                    mapped_resources.push(format!("cdk:{}.{}", spec.construct_name, node.id));
                    return true;
                }
                _ => {}
            }
        }
    }
    let _ = writeln!(
        body,
        "    // TODO(IAC_UNMAPPED_RESOURCE_TYPE): Service '{tf_type}' ({}) has no CDK construct mapping",
        sanitize_ts_string(&redact_untrusted_text(&node.label))
    );
    false
}

pub(super) fn unique_ts_var(prefix: &str, raw: &str, used: &mut BTreeSet<String>) -> String {
    let mut ident = String::from(prefix);
    ident.push('_');
    for ch in raw.chars() {
        ident.push(if ch.is_ascii_alphanumeric() {
            ch.to_ascii_lowercase()
        } else {
            '_'
        });
    }
    if used.insert(ident.clone()) {
        return ident;
    }
    let mut idx = 2usize;
    loop {
        let cand = format!("{ident}_{idx}");
        if used.insert(cand.clone()) {
            return cand;
        }
        idx += 1;
    }
}

pub(super) fn pascal_ident(raw: &str, fallback: &str) -> String {
    let mut out = String::new();
    let mut upper = true;
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(if upper { ch.to_ascii_uppercase() } else { ch });
            upper = false;
        } else {
            upper = true;
        }
    }
    if out.is_empty() || !out.chars().next().is_some_and(|c| c.is_ascii_alphabetic()) {
        format!("{fallback}{out}")
    } else {
        out
    }
}

pub(super) fn sanitize_ts_string(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '\'' => out.push_str("\\'"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            other => out.push(other),
        }
    }
    out
}
