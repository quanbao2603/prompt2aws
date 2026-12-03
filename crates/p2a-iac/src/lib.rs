//! Pure deterministic Terraform HCL baseline generator (`p2a-iac`, `AGENTS.md` §4 & §8).
//!
//! Architectural invariants:
//! - 100% offline & `wasm32-unknown-unknown` clean (never shells out to `terraform`,
//!   never executes `terraform apply` or `terraform destroy`).
//! - Blocks generation on blocking `p2a-validator` errors or plaintext secrets in variables/custom_args.
//! - Emits deterministic `providers.tf`, `variables.tf`, `main.tf`, `outputs.tf` with provenance
//!   and explicit `requires_approval = true`.

pub mod cfn_import;
pub mod hcl_validate;
pub mod tf_import;
pub mod tf_json_import;

pub use cfn_import::{import_cloudformation_template, MAX_CFN_RESOURCES};
pub use hcl_validate::{
    parse_hcl_blocks, validate_hcl_files, HclDiagnostic, HclSeverity, HclValidationReport,
    ParsedHclBlock, MAX_HCL_BYTES, MAX_HCL_DEPTH,
};
pub use tf_import::{import_terraform_hcl, IacImportPreview, OpaqueIacResource};
pub use tf_json_import::import_terraform_json;

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use p2a_catalog::{CatalogRegistry, ResolvedRule};
use p2a_schema::{
    canonicalize_document, fingerprint_full, fingerprint_topology, ArchitectureDocument,
    ContainerKind, ValidationReport,
};
use p2a_security::Redactor;
use p2a_validator::{ArchitectureValidator, ValidatorOptions};
use serde::{Deserialize, Serialize};
use thiserror::Error;

pub const IAC_GENERATOR_VERSION: &str = "p2a-iac/1";

#[derive(Debug, Error)]
pub enum IacError {
    #[error("[IAC_VALIDATION_BLOCKED] validation blocked Terraform generation with {} error(s)", report.errors().count())]
    ValidationBlocked { report: ValidationReport },

    #[error("[IAC_SECRET_HYGIENE_BLOCKED] plaintext secret detected in {location}; use secret references or variables without defaults")]
    SecretDetected { location: String },

    #[error("[IAC_DEPENDENCY_CYCLE] circular iac_dependency detected involving: {cycle_nodes}")]
    DependencyCycle { cycle_nodes: String },

    #[error("[IAC_PAGE_NOT_FOUND] page '{page_id}' not found")]
    PageNotFound { page_id: String },

    #[error("[IAC_INTERNAL] {message}")]
    Internal { message: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct IacWarning {
    pub code: String,
    pub element_id: String,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IacProvenance {
    pub generator_version: String,
    pub document_id: String,
    pub document_revision: u64,
    pub page_id: String,
    pub topology_fingerprint: String,
    pub full_fingerprint: String,
    pub catalog_content_hash: String,
}

/// Deterministic Terraform HCL preview bundle (always `requires_approval = true`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerraformBundle {
    pub provenance: IacProvenance,
    pub files: BTreeMap<String, String>,
    pub mapped_resources: Vec<String>,
    pub unmapped_ids: Vec<String>,
    pub warnings: Vec<IacWarning>,
    pub requires_approval: bool,
}

/// Generates a deterministic offline Terraform HCL baseline bundle for a validated page.
pub fn generate_terraform_bundle(
    doc: &ArchitectureDocument,
    registry: &CatalogRegistry,
    page_id: Option<&str>,
    validator_options: ValidatorOptions,
) -> Result<TerraformBundle, IacError> {
    let validator = ArchitectureValidator::new(registry);
    let report = validator.validate(doc, validator_options);
    if report.has_errors() {
        return Err(IacError::ValidationBlocked { report });
    }

    let canonical = canonicalize_document(doc);
    let page = match page_id {
        Some(pid) => canonical
            .pages
            .iter()
            .find(|p| p.id == pid)
            .ok_or_else(|| IacError::PageNotFound {
                page_id: pid.to_string(),
            })?,
        None => canonical
            .pages
            .first()
            .ok_or_else(|| IacError::PageNotFound {
                page_id: "<first>".to_string(),
            })?,
    };

    // Secret hygiene scan across profiles.iac.variables and all node/container custom_args.
    let redactor = Redactor::new();
    if let Some(iac) = canonical.profiles.iac.as_ref() {
        for (k, v) in &iac.variables {
            if redactor.contains_secret(&format!("{k}={v}")) {
                return Err(IacError::SecretDetected {
                    location: format!("profiles.iac.variables.{k}"),
                });
            }
        }
    }
    for node in &page.topology.nodes {
        if let Some(slot) = node.iac.as_ref() {
            for (k, v) in &slot.custom_args {
                if redactor.contains_secret(&format!("{k}={v}")) {
                    return Err(IacError::SecretDetected {
                        location: format!("nodes.{}.iac.custom_args.{k}", node.id),
                    });
                }
            }
        }
    }

    let topo_fp = fingerprint_topology(&canonical).map_err(|e| IacError::Internal {
        message: e.to_string(),
    })?;
    let full_fp = fingerprint_full(&canonical).map_err(|e| IacError::Internal {
        message: e.to_string(),
    })?;
    let default_region = canonical
        .meta
        .default_region
        .as_deref()
        .unwrap_or("us-east-1");
    let provider_ver = canonical
        .profiles
        .iac
        .as_ref()
        .and_then(|i| i.provider_version.as_deref())
        .unwrap_or("~> 5.0");

    let header = format!(
        "# Generated by {IAC_GENERATOR_VERSION} (offline deterministic baseline)\n\
         # Document: {} (revision {}, page '{}')\n\
         # Topology fingerprint: {topo_fp}\n\
         # IMPORTANT: Review carefully and run `terraform plan` before any manual apply.\n\n",
        canonical.meta.id, canonical.document_revision, page.id
    );

    let providers_tf = format!(
        "{header}terraform {{\n  required_version = \">= 1.6.0\"\n  required_providers {{\n    aws = {{\n      source  = \"hashicorp/aws\"\n      version = \"{}\"\n    }}\n  }}\n}}\n\nprovider \"aws\" {{\n  region = var.aws_region\n}}\n",
        escape_hcl(provider_ver)
    );

    let mut variables_tf = format!(
        "{header}variable \"aws_region\" {{\n  type    = string\n  default = \"{}\"\n}}\n\nvariable \"project_name\" {{\n  type    = string\n  default = \"{}\"\n}}\n",
        escape_hcl(default_region),
        escape_hcl(&hcl_ident(&canonical.meta.id))
    );
    if let Some(iac) = canonical.profiles.iac.as_ref() {
        for (k, v) in &iac.variables {
            let ident = hcl_ident(k);
            let _ = writeln!(
                variables_tf,
                "\nvariable \"{ident}\" {{\n  default = {}\n}}",
                json_to_hcl_literal(v)
            );
        }
    }

    let mut main_tf = header.clone();
    let mut outputs_tf = header;
    let mut mapped_resources: Vec<String> = Vec::new();
    let mut unmapped_ids: Vec<String> = Vec::new();
    let mut warnings: Vec<IacWarning> = Vec::new();
    let mut tf_ref_by_element: BTreeMap<String, String> = BTreeMap::new();

    // 1. Containers -> AWS VPC / Subnet / Security Group resources.
    let mut subnet_idx = 0usize;
    for c in &page.topology.containers {
        let ident = hcl_ident(&c.id);
        match c.kind {
            ContainerKind::Vpc => {
                let addr = format!("aws_vpc.{ident}");
                tf_ref_by_element.insert(c.id.clone(), addr.clone());
                mapped_resources.push(addr);
                let _ = writeln!(
                    main_tf,
                    "resource \"aws_vpc\" \"{ident}\" {{\n  cidr_block           = \"10.0.0.0/16\"\n  enable_dns_support   = true\n  enable_dns_hostnames = true\n  tags = {{\n    Name      = \"{}\"\n    ManagedBy = \"prompt2aws\"\n  }}\n}}\n",
                    escape_hcl(&c.label)
                );
                let _ = writeln!(
                    outputs_tf,
                    "output \"vpc_{ident}_id\" {{\n  value = aws_vpc.{ident}.id\n}}\n"
                );
            }
            ContainerKind::PublicSubnet | ContainerKind::PrivateSubnet => {
                subnet_idx += 1;
                let vpc_ref = find_ancestor_vpc(&c.parent, &page.topology.containers)
                    .map(|vid| format!("aws_vpc.{}.id", hcl_ident(vid)))
                    .unwrap_or_else(|| "\"<attach-vpc-id>\"".to_string());
                let is_pub = c.kind == ContainerKind::PublicSubnet;
                let addr = format!("aws_subnet.{ident}");
                tf_ref_by_element.insert(c.id.clone(), addr.clone());
                mapped_resources.push(addr);
                let _ = writeln!(
                    main_tf,
                    "resource \"aws_subnet\" \"{ident}\" {{\n  vpc_id                  = {vpc_ref}\n  cidr_block              = \"10.0.{subnet_idx}.0/24\"\n  map_public_ip_on_launch = {is_pub}\n  tags = {{\n    Name      = \"{}\"\n    ManagedBy = \"prompt2aws\"\n  }}\n}}\n",
                    escape_hcl(&c.label)
                );
            }
            ContainerKind::SecurityGroup => {
                let vpc_ref = find_ancestor_vpc(&c.parent, &page.topology.containers)
                    .map(|vid| format!("aws_vpc.{}.id", hcl_ident(vid)))
                    .unwrap_or_else(|| "\"<attach-vpc-id>\"".to_string());
                let addr = format!("aws_security_group.{ident}");
                tf_ref_by_element.insert(c.id.clone(), addr.clone());
                mapped_resources.push(addr);
                let _ = writeln!(
                    main_tf,
                    "resource \"aws_security_group\" \"{ident}\" {{\n  name   = \"${{var.project_name}}-{ident}\"\n  vpc_id = {vpc_ref}\n  tags = {{\n    Name      = \"{}\"\n    ManagedBy = \"prompt2aws\"\n  }}\n}}\n",
                    escape_hcl(&c.label)
                );
            }
            _ => {}
        }
    }

    // Pre-register node resource addresses so `depends_on` resolves cleanly across edges.
    let mut node_tf_type: BTreeMap<String, String> = BTreeMap::new();
    for node in &page.topology.nodes {
        let explicit = node.iac.as_ref().and_then(|s| s.resource_type.clone());
        let curated =
            node.catalog_ref
                .as_ref()
                .and_then(|cref| match registry.rule_for(&cref.entry_id) {
                    ResolvedRule::Curated(rule) => rule.terraform_resource.clone(),
                    ResolvedRule::Fallback(_) => None,
                });
        let inferred = node
            .catalog_ref
            .as_ref()
            .and_then(|cref| infer_terraform_resource_by_slug(&cref.slug))
            .map(str::to_string);
        if let Some(tf_type) = explicit.or(curated).or(inferred) {
            let ident = node
                .iac
                .as_ref()
                .and_then(|s| s.resource_name.as_deref())
                .map(hcl_ident)
                .unwrap_or_else(|| hcl_ident(&node.id));
            let addr = format!("{tf_type}.{ident}");
            tf_ref_by_element.insert(node.id.clone(), addr);
            node_tf_type.insert(node.id.clone(), tf_type);
        } else {
            unmapped_ids.push(node.id.clone());
            warnings.push(IacWarning {
                code: "IAC_UNSUPPORTED_RESOURCE".to_string(),
                element_id: node.id.clone(),
                message: format!(
                    "node '{}' has no curated Terraform resource template; omitted from main.tf",
                    node.id
                ),
            });
        }
    }

    // Build dependency map from edges with `iac_dependency == Some(true)` and reject cycles (Refactor R9).
    let mut deps_by_node: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut raw_dep_graph: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for edge in &page.topology.edges {
        if edge.iac_dependency == Some(true) {
            raw_dep_graph
                .entry(edge.from.as_str())
                .or_default()
                .push(edge.to.as_str());
            if let Some(target_ref) = tf_ref_by_element.get(&edge.to) {
                deps_by_node
                    .entry(edge.from.clone())
                    .or_default()
                    .insert(target_ref.clone());
            }
        }
    }
    detect_iac_dependency_cycle(&raw_dep_graph)?;

    // 2. Nodes -> Terraform resource blocks.
    for node in &page.topology.nodes {
        let Some(tf_type) = node_tf_type.get(&node.id) else {
            continue;
        };
        let Some(addr) = tf_ref_by_element.get(&node.id) else {
            continue;
        };
        let ident = addr
            .split_once('.')
            .map(|(_, name)| name)
            .unwrap_or(&node.id);
        mapped_resources.push(addr.clone());

        let _ = writeln!(main_tf, "resource \"{tf_type}\" \"{ident}\" {{");
        let _ = writeln!(
            main_tf,
            "  # Semantic node: '{}' ({})",
            escape_hcl(&node.id),
            escape_hcl(&node.label)
        );
        let vpc_ref = find_ancestor_vpc(&node.parent, &page.topology.containers)
            .map(|vid| format!("aws_vpc.{}.id", hcl_ident(vid)));
        let subnet_refs: Vec<String> = page
            .topology
            .containers
            .iter()
            .filter(|c| {
                matches!(
                    c.kind,
                    ContainerKind::PublicSubnet | ContainerKind::PrivateSubnet
                )
            })
            .map(|c| format!("aws_subnet.{}.id", hcl_ident(&c.id)))
            .collect();
        let public_subnet_refs: Vec<String> = page
            .topology
            .containers
            .iter()
            .filter(|c| c.kind == ContainerKind::PublicSubnet)
            .map(|c| format!("aws_subnet.{}.id", hcl_ident(&c.id)))
            .collect();
        let private_subnet_refs: Vec<String> = page
            .topology
            .containers
            .iter()
            .filter(|c| c.kind == ContainerKind::PrivateSubnet)
            .map(|c| format!("aws_subnet.{}.id", hcl_ident(&c.id)))
            .collect();

        let mut companion_hcl = String::new();
        match tf_type.as_str() {
            "aws_s3_bucket" => {
                let _ = writeln!(
                    main_tf,
                    "  bucket_prefix = \"${{var.project_name}}-{ident}-\""
                );
            }
            "aws_sqs_queue" => {
                let _ = writeln!(main_tf, "  name = \"${{var.project_name}}-{ident}\"");
            }
            "aws_sns_topic" => {
                let _ = writeln!(main_tf, "  name = \"${{var.project_name}}-{ident}\"");
            }
            "aws_dynamodb_table" => {
                let _ = writeln!(
                    main_tf,
                    "  name         = \"${{var.project_name}}-{ident}\""
                );
                let _ = writeln!(main_tf, "  billing_mode = \"PAY_PER_REQUEST\"");
                let _ = writeln!(main_tf, "  hash_key     = \"id\"");
                let _ = writeln!(
                    main_tf,
                    "  attribute {{\n    name = \"id\"\n    type = \"S\"\n  }}"
                );
            }
            "aws_ecr_repository" => {
                let _ = writeln!(main_tf, "  name = \"${{var.project_name}}-{ident}\"");
            }
            "aws_ecs_cluster" => {
                let _ = writeln!(main_tf, "  name = \"${{var.project_name}}-{ident}\"");
            }
            "aws_lambda_function" => {
                let _ = writeln!(
                    main_tf,
                    "  function_name = \"${{var.project_name}}-{ident}\""
                );
                let _ = writeln!(main_tf, "  runtime       = \"provided.al2023\"");
                let _ = writeln!(main_tf, "  handler       = \"bootstrap\"");
                let _ = writeln!(main_tf, "  role          = \"<attach-iam-role-arn>\"");
            }
            "aws_lb" => {
                let lb_type = if node.label.to_ascii_lowercase().contains("network")
                    || node.id.to_ascii_lowercase().contains("nlb")
                {
                    "network"
                } else {
                    "application"
                };
                let lb_subnets = if !public_subnet_refs.is_empty() {
                    format!("[{}]", public_subnet_refs.join(", "))
                } else if !subnet_refs.is_empty() {
                    format!("[{}]", subnet_refs.join(", "))
                } else {
                    "[]".to_string()
                };
                let _ = writeln!(
                    main_tf,
                    "  name               = \"${{var.project_name}}-{ident}\""
                );
                let _ = writeln!(main_tf, "  internal           = false");
                let _ = writeln!(main_tf, "  load_balancer_type = \"{lb_type}\"");
                let _ = writeln!(main_tf, "  subnets            = {lb_subnets}");
                let tg_vpc = vpc_ref
                    .clone()
                    .unwrap_or_else(|| "\"<attach-vpc-id>\"".to_string());
                let tg_proto = if lb_type == "network" { "TCP" } else { "HTTP" };
                let _ = writeln!(
                    companion_hcl,
                    "resource \"aws_lb_target_group\" \"{ident}_tg\" {{\n  name     = \"${{var.project_name}}-{ident}-tg\"\n  port     = 80\n  protocol = \"{tg_proto}\"\n  vpc_id   = {tg_vpc}\n  tags = {{\n    Name      = \"{} Target Group\"\n    ManagedBy = \"prompt2aws\"\n  }}\n}}\n",
                    escape_hcl(&node.label)
                );
                mapped_resources.push(format!("aws_lb_target_group.{ident}_tg"));
            }
            "aws_cloudfront_distribution" => {
                let _ = writeln!(main_tf, "  enabled = true");
                let _ = writeln!(main_tf, "  comment = \"{}\"", escape_hcl(&node.label));
                let _ = writeln!(
                    main_tf,
                    "  origin {{\n    domain_name = \"origin.example.internal\"\n    origin_id   = \"{ident}-origin\"\n  }}"
                );
                let _ = writeln!(
                    main_tf,
                    "  default_cache_behavior {{\n    allowed_methods        = [\"GET\", \"HEAD\"]\n    cached_methods         = [\"GET\", \"HEAD\"]\n    target_origin_id       = \"{ident}-origin\"\n    viewer_protocol_policy = \"redirect-to-https\"\n    forwarded_values {{\n      query_string = false\n      cookies {{\n        forward = \"none\"\n      }}\n    }}\n  }}"
                );
                let _ = writeln!(
                    main_tf,
                    "  restrictions {{\n    geo_restriction {{\n      restriction_type = \"none\"\n    }}\n  }}"
                );
                let _ = writeln!(
                    main_tf,
                    "  viewer_certificate {{\n    cloudfront_default_certificate = true\n  }}"
                );
            }
            "aws_apigatewayv2_api" => {
                let _ = writeln!(
                    main_tf,
                    "  name          = \"${{var.project_name}}-{ident}\""
                );
                let _ = writeln!(main_tf, "  protocol_type = \"HTTP\"");
            }
            "aws_db_instance" => {
                let db_subnets = if !private_subnet_refs.is_empty() {
                    format!("[{}]", private_subnet_refs.join(", "))
                } else if !subnet_refs.is_empty() {
                    format!("[{}]", subnet_refs.join(", "))
                } else {
                    "[]".to_string()
                };
                let _ = writeln!(
                    main_tf,
                    "  identifier                  = \"${{var.project_name}}-{ident}\""
                );
                let _ = writeln!(main_tf, "  engine                      = \"postgres\"");
                let _ = writeln!(main_tf, "  instance_class              = \"db.t4g.medium\"");
                let _ = writeln!(main_tf, "  allocated_storage           = 20");
                let _ = writeln!(main_tf, "  manage_master_user_password = true");
                let _ = writeln!(main_tf, "  username                    = \"dbadmin\"");
                let _ = writeln!(
                    main_tf,
                    "  db_subnet_group_name        = aws_db_subnet_group.{ident}_subnets.name"
                );
                let _ = writeln!(main_tf, "  skip_final_snapshot         = true");
                let _ = writeln!(
                    companion_hcl,
                    "resource \"aws_db_subnet_group\" \"{ident}_subnets\" {{\n  name       = \"${{var.project_name}}-{ident}-subnets\"\n  subnet_ids = {db_subnets}\n  tags = {{\n    Name      = \"{} DB Subnets\"\n    ManagedBy = \"prompt2aws\"\n  }}\n}}\n",
                    escape_hcl(&node.label)
                );
                mapped_resources.push(format!("aws_db_subnet_group.{ident}_subnets"));
            }
            "aws_elasticache_replication_group" => {
                let _ = writeln!(
                    main_tf,
                    "  replication_group_id = \"${{var.project_name}}-{ident}\""
                );
                let _ = writeln!(
                    main_tf,
                    "  description          = \"{}\"",
                    escape_hcl(&node.label)
                );
                let _ = writeln!(main_tf, "  engine               = \"redis\"");
                let _ = writeln!(main_tf, "  node_type            = \"cache.t4g.micro\"");
                let _ = writeln!(main_tf, "  num_cache_clusters   = 2");
            }
            "aws_internet_gateway" => {
                let igw_vpc = vpc_ref
                    .clone()
                    .unwrap_or_else(|| "\"<attach-vpc-id>\"".to_string());
                let _ = writeln!(main_tf, "  vpc_id = {igw_vpc}");
            }
            "aws_nat_gateway" => {
                let nat_subnet = public_subnet_refs
                    .first()
                    .or(subnet_refs.first())
                    .cloned()
                    .unwrap_or_else(|| "\"<attach-public-subnet-id>\"".to_string());
                let _ = writeln!(main_tf, "  allocation_id = \"<attach-eip-allocation-id>\"");
                let _ = writeln!(main_tf, "  subnet_id     = {nat_subnet}");
            }
            "aws_iam_role" => {
                let _ = writeln!(main_tf, "  name = \"${{var.project_name}}-{ident}\"");
                let _ = writeln!(
                    main_tf,
                    "  assume_role_policy = jsonencode({{\n    Version = \"2012-10-17\"\n    Statement = [{{\n      Effect    = \"Allow\"\n      Action    = \"sts:AssumeRole\"\n      Principal = {{ Service = \"ec2.amazonaws.com\" }}\n    }}]\n  }})"
                );
            }
            "aws_route53_zone" => {
                let _ = writeln!(main_tf, "  name = \"example.internal\"");
            }
            "aws_wafv2_web_acl" => {
                let _ = writeln!(main_tf, "  name  = \"${{var.project_name}}-{ident}\"");
                let _ = writeln!(main_tf, "  scope = \"CLOUDFRONT\"");
                let _ = writeln!(main_tf, "  default_action {{\n    allow {{}}\n  }}");
                let _ = writeln!(
                    main_tf,
                    "  visibility_config {{\n    cloudwatch_metrics_enabled = true\n    metric_name                = \"{ident}\"\n    sampled_requests_enabled   = true\n  }}"
                );
            }
            "aws_cloudwatch_log_group" => {
                let _ = writeln!(
                    main_tf,
                    "  name              = \"/prompt2aws/${{var.project_name}}/{ident}\""
                );
                let _ = writeln!(main_tf, "  retention_in_days = 30");
            }
            "aws_cognito_user_pool" => {
                let _ = writeln!(main_tf, "  name = \"${{var.project_name}}-{ident}\"");
            }
            "aws_cloudwatch_event_bus" => {
                let _ = writeln!(main_tf, "  name = \"${{var.project_name}}-{ident}\"");
            }
            "aws_eks_cluster" => {
                let _ = writeln!(main_tf, "  name     = \"${{var.project_name}}-{ident}\"");
                let _ = writeln!(main_tf, "  role_arn = \"<attach-eks-role-arn>\"");
                let eks_subnets = if !private_subnet_refs.is_empty() {
                    format!("[{}]", private_subnet_refs.join(", "))
                } else {
                    "[]".to_string()
                };
                let _ = writeln!(
                    main_tf,
                    "  vpc_config {{\n    subnet_ids = {eks_subnets}\n  }}"
                );
            }
            "aws_instance" => {
                let _ = writeln!(main_tf, "  ami           = \"<attach-ami-id>\"");
                let _ = writeln!(main_tf, "  instance_type = \"t3.medium\"");
            }
            _ => {
                let _ = writeln!(
                    main_tf,
                    "  # Configure provider-specific arguments before `terraform plan`"
                );
            }
        }
        if let Some(slot) = node.iac.as_ref() {
            for (k, v) in &slot.custom_args {
                let _ = writeln!(main_tf, "  {} = {}", hcl_ident(k), json_to_hcl_literal(v));
            }
        }
        if let Some(deps) = deps_by_node.get(&node.id) {
            let list: Vec<&str> = deps.iter().map(String::as_str).collect();
            if !list.is_empty() {
                let _ = writeln!(main_tf, "  depends_on = [{}]", list.join(", "));
            }
        }
        let _ = writeln!(
            main_tf,
            "  tags = {{\n    Name      = \"{}\"\n    ManagedBy = \"prompt2aws\"\n  }}\n}}\n",
            escape_hcl(&node.label)
        );
        if !companion_hcl.is_empty() {
            main_tf.push_str(&companion_hcl);
        }
    }

    let mut files = BTreeMap::new();
    files.insert("providers.tf".to_string(), providers_tf);
    files.insert("variables.tf".to_string(), variables_tf);
    files.insert("main.tf".to_string(), main_tf);
    files.insert("outputs.tf".to_string(), outputs_tf);

    Ok(TerraformBundle {
        provenance: IacProvenance {
            generator_version: IAC_GENERATOR_VERSION.to_string(),
            document_id: canonical.meta.id,
            document_revision: canonical.document_revision,
            page_id: page.id.clone(),
            topology_fingerprint: topo_fp,
            full_fingerprint: full_fp,
            catalog_content_hash: registry.catalog().content_hash.clone(),
        },
        files,
        mapped_resources,
        unmapped_ids,
        warnings,
        requires_approval: true,
    })
}

fn detect_iac_dependency_cycle(graph: &BTreeMap<&str, Vec<&str>>) -> Result<(), IacError> {
    // 0 = unvisited, 1 = visiting (on stack), 2 = done
    let mut state: BTreeMap<&str, u8> = BTreeMap::new();
    let mut stack: Vec<&str> = Vec::new();
    for &start in graph.keys() {
        if state.get(start).copied().unwrap_or(0) != 0 {
            continue;
        }
        if let Some(cycle) = dfs_cycle(start, graph, &mut state, &mut stack) {
            return Err(IacError::DependencyCycle {
                cycle_nodes: cycle.join(" -> "),
            });
        }
    }
    Ok(())
}

fn dfs_cycle<'a>(
    node: &'a str,
    graph: &BTreeMap<&'a str, Vec<&'a str>>,
    state: &mut BTreeMap<&'a str, u8>,
    stack: &mut Vec<&'a str>,
) -> Option<Vec<&'a str>> {
    state.insert(node, 1);
    stack.push(node);
    if let Some(neighbors) = graph.get(node) {
        for &next in neighbors {
            match state.get(next).copied().unwrap_or(0) {
                1 => {
                    let pos = stack.iter().position(|&n| n == next).unwrap_or(0);
                    let mut cycle = stack[pos..].to_vec();
                    cycle.push(next);
                    return Some(cycle);
                }
                0 => {
                    if let Some(cycle) = dfs_cycle(next, graph, state, stack) {
                        return Some(cycle);
                    }
                }
                _ => {}
            }
        }
    }
    stack.pop();
    state.insert(node, 2);
    None
}

fn infer_terraform_resource_by_slug(raw_slug: &str) -> Option<&'static str> {
    let s = raw_slug.to_ascii_lowercase();
    if s.contains("cloudfront") {
        Some("aws_cloudfront_distribution")
    } else if s.contains("load-balancer")
        || s.contains("load_balancer")
        || s.contains("alb")
        || s.contains("nlb")
        || s.contains("elb")
    {
        Some("aws_lb")
    } else if s.contains("api-gateway") || s.contains("api_gateway") {
        Some("aws_apigatewayv2_api")
    } else if s.contains("rds") || s.contains("aurora") || s.contains("relational-database") {
        Some("aws_db_instance")
    } else if s.contains("elasticache") || s.contains("redis") || s.contains("memcached") {
        Some("aws_elasticache_replication_group")
    } else if s.contains("internet-gateway") || s.contains("internet_gateway") || s == "igw" {
        Some("aws_internet_gateway")
    } else if s.contains("nat-gateway") || s.contains("nat_gateway") || s == "nat" {
        Some("aws_nat_gateway")
    } else if s.contains("identity-and-access-management") || s.contains("iam") {
        Some("aws_iam_role")
    } else if s.contains("simple-storage-service") || s == "s3" {
        Some("aws_s3_bucket")
    } else if s.contains("dynamodb") {
        Some("aws_dynamodb_table")
    } else if s.contains("simple-queue-service") || s == "sqs" {
        Some("aws_sqs_queue")
    } else if s.contains("simple-notification-service") || s == "sns" {
        Some("aws_sns_topic")
    } else if s.contains("lambda") {
        Some("aws_lambda_function")
    } else if s.contains("elastic-container-service") || s == "ecs" || s.contains("fargate") {
        Some("aws_ecs_cluster")
    } else if s.contains("elastic-kubernetes-service") || s == "eks" {
        Some("aws_eks_cluster")
    } else if s.contains("elastic-container-registry") || s == "ecr" {
        Some("aws_ecr_repository")
    } else if s.contains("ec2") {
        Some("aws_instance")
    } else if s.contains("route-53") || s.contains("route_53") {
        Some("aws_route53_zone")
    } else if s.contains("waf") {
        Some("aws_wafv2_web_acl")
    } else if s.contains("cognito") {
        Some("aws_cognito_user_pool")
    } else if s.contains("eventbridge") {
        Some("aws_cloudwatch_event_bus")
    } else if s.contains("step-functions") || s.contains("step_functions") {
        Some("aws_sfn_state_machine")
    } else if s.contains("cloudwatch") {
        Some("aws_cloudwatch_log_group")
    } else if s.contains("kms") || s.contains("key-management") {
        Some("aws_kms_key")
    } else if s.contains("secrets-manager") || s.contains("secrets_manager") {
        Some("aws_secretsmanager_secret")
    } else if s.contains("kinesis") {
        Some("aws_kinesis_stream")
    } else if s.contains("efs") {
        Some("aws_efs_file_system")
    } else if s.contains("athena") {
        Some("aws_athena_workgroup")
    } else if s.contains("glue") {
        Some("aws_glue_catalog_database")
    } else {
        None
    }
}

fn find_ancestor_vpc<'a>(
    parent: &'a Option<String>,
    containers: &'a [p2a_schema::Container],
) -> Option<&'a str> {
    let mut cur = parent.as_deref();
    for _ in 0..16 {
        let id = cur?;
        let found = containers.iter().find(|c| c.id == id)?;
        if found.kind == ContainerKind::Vpc {
            return Some(found.id.as_str());
        }
        cur = found.parent.as_deref();
    }
    None
}

fn hcl_ident(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len().max(1));
    for (idx, ch) in raw.chars().enumerate() {
        let ok = ch.is_ascii_alphanumeric() || ch == '_' || ch == '-';
        if idx == 0 {
            out.push(if ch.is_ascii_alphabetic() || ch == '_' {
                ch.to_ascii_lowercase()
            } else {
                'r'
            });
        } else {
            out.push(if ok { ch.to_ascii_lowercase() } else { '_' });
        }
    }
    if out.is_empty() {
        out.push_str("res");
    }
    out
}

fn escape_hcl(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '$' => out.push_str("$$"),
            other => out.push(other),
        }
    }
    out
}

fn json_to_hcl_literal(val: &serde_json::Value) -> String {
    match val {
        serde_json::Value::Null => "null".to_string(),
        serde_json::Value::Bool(b) => b.to_string(),
        serde_json::Value::Number(n) => n.to_string(),
        serde_json::Value::String(s) => format!("\"{}\"", escape_hcl(s)),
        serde_json::Value::Array(arr) => {
            let items: Vec<String> = arr.iter().map(json_to_hcl_literal).collect();
            format!("[{}]", items.join(", "))
        }
        serde_json::Value::Object(map) => {
            let pairs: Vec<String> = map
                .iter()
                .map(|(k, v)| format!("{} = {}", hcl_ident(k), json_to_hcl_literal(v)))
                .collect();
            format!("{{ {} }}", pairs.join(", "))
        }
    }
}
