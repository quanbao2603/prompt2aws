//! Deterministic Terraform HCL file emitters (`providers.tf`, `variables.tf`, `main.tf`, `outputs.tf`).

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use p2a_schema::{ArchitectureDocument, ArchitecturePage, ContainerKind, Node};

use crate::mapping::find_ancestor_vpc;
use crate::IAC_GENERATOR_VERSION;

/// Precomputed subnet address lists for deterministic VPC/subnet wiring.
pub(crate) struct SubnetRefs {
    all: Vec<String>,
    public: Vec<String>,
    private: Vec<String>,
}

impl SubnetRefs {
    pub(crate) fn from_page(page: &ArchitecturePage) -> Self {
        let all = page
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
        let public = page
            .topology
            .containers
            .iter()
            .filter(|c| c.kind == ContainerKind::PublicSubnet)
            .map(|c| format!("aws_subnet.{}.id", hcl_ident(&c.id)))
            .collect();
        let private = page
            .topology
            .containers
            .iter()
            .filter(|c| c.kind == ContainerKind::PrivateSubnet)
            .map(|c| format!("aws_subnet.{}.id", hcl_ident(&c.id)))
            .collect();
        Self {
            all,
            public,
            private,
        }
    }
}

/// Accumulator for emitting `main.tf`, `outputs.tf`, and resource address tables.
pub(crate) struct MainTfEmitter {
    pub(crate) main_tf: String,
    pub(crate) outputs_tf: String,
    pub(crate) mapped_resources: Vec<String>,
    pub(crate) tf_ref_by_element: BTreeMap<String, String>,
}

impl MainTfEmitter {
    pub(crate) fn new(header: &str) -> Self {
        Self {
            main_tf: header.to_string(),
            outputs_tf: header.to_string(),
            mapped_resources: Vec::new(),
            tf_ref_by_element: BTreeMap::new(),
        }
    }

    /// Emits VPC, Subnet, and Security Group container resources into `main.tf` and `outputs.tf`.
    pub(crate) fn emit_containers(&mut self, page: &ArchitecturePage) {
        let mut subnet_idx = 0usize;
        for c in &page.topology.containers {
            let ident = hcl_ident(&c.id);
            match c.kind {
                ContainerKind::Vpc => {
                    let addr = format!("aws_vpc.{ident}");
                    self.tf_ref_by_element.insert(c.id.clone(), addr.clone());
                    self.mapped_resources.push(addr);
                    let _ = writeln!(
                        self.main_tf,
                        "resource \"aws_vpc\" \"{ident}\" {{\n  cidr_block           = \"10.0.0.0/16\"\n  enable_dns_support   = true\n  enable_dns_hostnames = true\n  tags = {{\n    Name      = \"{}\"\n    ManagedBy = \"prompt2aws\"\n  }}\n}}\n",
                        escape_hcl(&c.label)
                    );
                    let _ = writeln!(
                        self.outputs_tf,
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
                    self.tf_ref_by_element.insert(c.id.clone(), addr.clone());
                    self.mapped_resources.push(addr);
                    let _ = writeln!(
                        self.main_tf,
                        "resource \"aws_subnet\" \"{ident}\" {{\n  vpc_id                  = {vpc_ref}\n  cidr_block              = \"10.0.{subnet_idx}.0/24\"\n  map_public_ip_on_launch = {is_pub}\n  tags = {{\n    Name      = \"{}\"\n    ManagedBy = \"prompt2aws\"\n  }}\n}}\n",
                        escape_hcl(&c.label)
                    );
                }
                ContainerKind::SecurityGroup => {
                    let vpc_ref = find_ancestor_vpc(&c.parent, &page.topology.containers)
                        .map(|vid| format!("aws_vpc.{}.id", hcl_ident(vid)))
                        .unwrap_or_else(|| "\"<attach-vpc-id>\"".to_string());
                    let addr = format!("aws_security_group.{ident}");
                    self.tf_ref_by_element.insert(c.id.clone(), addr.clone());
                    self.mapped_resources.push(addr);
                    let _ = writeln!(
                        self.main_tf,
                        "resource \"aws_security_group\" \"{ident}\" {{\n  name   = \"${{var.project_name}}-{ident}\"\n  vpc_id = {vpc_ref}\n  tags = {{\n    Name      = \"{}\"\n    ManagedBy = \"prompt2aws\"\n  }}\n}}\n",
                        escape_hcl(&c.label)
                    );
                }
                _ => {}
            }
        }
    }

    /// Emits Terraform resource blocks for every mapped node on `page`.
    pub(crate) fn emit_nodes(
        &mut self,
        page: &ArchitecturePage,
        node_tf_type: &BTreeMap<String, String>,
        deps_by_node: &BTreeMap<String, BTreeSet<String>>,
    ) {
        let subnets = SubnetRefs::from_page(page);
        for node in &page.topology.nodes {
            let Some(tf_type) = node_tf_type.get(&node.id) else {
                continue;
            };
            let Some(addr) = self.tf_ref_by_element.get(&node.id).cloned() else {
                continue;
            };
            let ident = addr
                .split_once('.')
                .map(|(_, name)| name)
                .unwrap_or(&node.id);
            self.mapped_resources.push(addr.clone());

            let _ = writeln!(self.main_tf, "resource \"{tf_type}\" \"{ident}\" {{");
            let _ = writeln!(
                self.main_tf,
                "  # Semantic node: '{}' ({})",
                escape_hcl(&node.id),
                escape_hcl(&node.label)
            );
            let vpc_ref = find_ancestor_vpc(&node.parent, &page.topology.containers)
                .map(|vid| format!("aws_vpc.{}.id", hcl_ident(vid)));

            let mut companion_hcl = String::new();
            self.emit_resource_body(
                tf_type,
                ident,
                node,
                vpc_ref.as_deref(),
                &subnets,
                &mut companion_hcl,
            );
            append_custom_args_and_deps(&mut self.main_tf, node, deps_by_node.get(&node.id));

            let _ = writeln!(
                self.main_tf,
                "  tags = {{\n    Name      = \"{}\"\n    ManagedBy = \"prompt2aws\"\n  }}\n}}\n",
                escape_hcl(&node.label)
            );
            if !companion_hcl.is_empty() {
                self.main_tf.push_str(&companion_hcl);
            }
        }
    }

    fn emit_resource_body(
        &mut self,
        tf_type: &str,
        ident: &str,
        node: &Node,
        vpc_ref: Option<&str>,
        subnets: &SubnetRefs,
        companion_hcl: &mut String,
    ) {
        if self.emit_compute_storage_body(tf_type, ident, subnets) {
            return;
        }
        if self.emit_network_edge_body(tf_type, ident, node, vpc_ref, subnets, companion_hcl) {
            return;
        }
        if self.emit_data_security_body(tf_type, ident, node, subnets, companion_hcl) {
            return;
        }
        let _ = writeln!(
            self.main_tf,
            "  # Configure provider-specific arguments before `terraform plan`"
        );
    }

    fn emit_compute_storage_body(
        &mut self,
        tf_type: &str,
        ident: &str,
        subnets: &SubnetRefs,
    ) -> bool {
        match tf_type {
            "aws_s3_bucket" => {
                let _ = writeln!(
                    self.main_tf,
                    "  bucket_prefix = \"${{var.project_name}}-{ident}-\""
                );
            }
            "aws_sqs_queue"
            | "aws_sns_topic"
            | "aws_ecr_repository"
            | "aws_ecs_cluster"
            | "aws_cognito_user_pool"
            | "aws_cloudwatch_event_bus" => {
                let _ = writeln!(self.main_tf, "  name = \"${{var.project_name}}-{ident}\"");
            }
            "aws_lambda_function" => {
                let _ = writeln!(
                    self.main_tf,
                    "  function_name = \"${{var.project_name}}-{ident}\"\n  runtime       = \"provided.al2023\"\n  handler       = \"bootstrap\"\n  role          = \"<attach-iam-role-arn>\""
                );
            }
            "aws_eks_cluster" => {
                let eks_subnets = if !subnets.private.is_empty() {
                    format!("[{}]", subnets.private.join(", "))
                } else {
                    "[]".to_string()
                };
                let _ = writeln!(
                    self.main_tf,
                    "  name     = \"${{var.project_name}}-{ident}\"\n  role_arn = \"<attach-eks-role-arn>\"\n  vpc_config {{\n    subnet_ids = {eks_subnets}\n  }}"
                );
            }
            "aws_instance" => {
                let _ = writeln!(
                    self.main_tf,
                    "  ami           = \"<attach-ami-id>\"\n  instance_type = \"t3.medium\""
                );
            }
            _ => return false,
        }
        true
    }

    fn emit_network_edge_body(
        &mut self,
        tf_type: &str,
        ident: &str,
        node: &Node,
        vpc_ref: Option<&str>,
        subnets: &SubnetRefs,
        companion_hcl: &mut String,
    ) -> bool {
        match tf_type {
            "aws_lb" => {
                let lb_type = if node.label.to_ascii_lowercase().contains("network")
                    || node.id.to_ascii_lowercase().contains("nlb")
                {
                    "network"
                } else {
                    "application"
                };
                let lb_subnets = format_subnet_list(&subnets.public, &subnets.all);
                let _ = writeln!(
                    self.main_tf,
                    "  name               = \"${{var.project_name}}-{ident}\"\n  internal           = false\n  load_balancer_type = \"{lb_type}\"\n  subnets            = {lb_subnets}"
                );
                let tg_vpc = vpc_ref.unwrap_or("\"<attach-vpc-id>\"");
                let tg_proto = if lb_type == "network" { "TCP" } else { "HTTP" };
                let _ = writeln!(
                    companion_hcl,
                    "resource \"aws_lb_target_group\" \"{ident}_tg\" {{\n  name     = \"${{var.project_name}}-{ident}-tg\"\n  port     = 80\n  protocol = \"{tg_proto}\"\n  vpc_id   = {tg_vpc}\n  tags = {{\n    Name      = \"{} Target Group\"\n    ManagedBy = \"prompt2aws\"\n  }}\n}}\n",
                    escape_hcl(&node.label)
                );
                self.mapped_resources
                    .push(format!("aws_lb_target_group.{ident}_tg"));
            }
            "aws_cloudfront_distribution" => {
                let _ = writeln!(
                    self.main_tf,
                    "  enabled = true\n  comment = \"{}\"\n  origin {{\n    domain_name = \"origin.example.internal\"\n    origin_id   = \"{ident}-origin\"\n  }}\n  default_cache_behavior {{\n    allowed_methods        = [\"GET\", \"HEAD\"]\n    cached_methods         = [\"GET\", \"HEAD\"]\n    target_origin_id       = \"{ident}-origin\"\n    viewer_protocol_policy = \"redirect-to-https\"\n    forwarded_values {{\n      query_string = false\n      cookies {{\n        forward = \"none\"\n      }}\n    }}\n  }}\n  restrictions {{\n    geo_restriction {{\n      restriction_type = \"none\"\n    }}\n  }}\n  viewer_certificate {{\n    cloudfront_default_certificate = true\n  }}",
                    escape_hcl(&node.label)
                );
            }
            "aws_apigatewayv2_api" => {
                let _ = writeln!(
                    self.main_tf,
                    "  name          = \"${{var.project_name}}-{ident}\"\n  protocol_type = \"HTTP\""
                );
            }
            "aws_internet_gateway" => {
                let igw_vpc = vpc_ref.unwrap_or("\"<attach-vpc-id>\"");
                let _ = writeln!(self.main_tf, "  vpc_id = {igw_vpc}");
            }
            "aws_nat_gateway" => {
                let nat_subnet = subnets
                    .public
                    .first()
                    .or(subnets.all.first())
                    .map(String::as_str)
                    .unwrap_or("\"<attach-public-subnet-id>\"");
                let _ = writeln!(
                    self.main_tf,
                    "  allocation_id = \"<attach-eip-allocation-id>\"\n  subnet_id     = {nat_subnet}"
                );
            }
            "aws_route53_zone" => {
                let _ = writeln!(self.main_tf, "  name = \"example.internal\"");
            }
            _ => return false,
        }
        true
    }

    fn emit_data_security_body(
        &mut self,
        tf_type: &str,
        ident: &str,
        node: &Node,
        subnets: &SubnetRefs,
        companion_hcl: &mut String,
    ) -> bool {
        match tf_type {
            "aws_dynamodb_table" => {
                let _ = writeln!(
                    self.main_tf,
                    "  name         = \"${{var.project_name}}-{ident}\"\n  billing_mode = \"PAY_PER_REQUEST\"\n  hash_key     = \"id\"\n  attribute {{\n    name = \"id\"\n    type = \"S\"\n  }}"
                );
            }
            "aws_db_instance" => {
                let db_subnets = format_subnet_list(&subnets.private, &subnets.all);
                let _ = writeln!(
                    self.main_tf,
                    "  identifier                  = \"${{var.project_name}}-{ident}\"\n  engine                      = \"postgres\"\n  instance_class              = \"db.t4g.medium\"\n  allocated_storage           = 20\n  manage_master_user_password = true\n  username                    = \"dbadmin\"\n  db_subnet_group_name        = aws_db_subnet_group.{ident}_subnets.name\n  skip_final_snapshot         = true"
                );
                let _ = writeln!(
                    companion_hcl,
                    "resource \"aws_db_subnet_group\" \"{ident}_subnets\" {{\n  name       = \"${{var.project_name}}-{ident}-subnets\"\n  subnet_ids = {db_subnets}\n  tags = {{\n    Name      = \"{} DB Subnets\"\n    ManagedBy = \"prompt2aws\"\n  }}\n}}\n",
                    escape_hcl(&node.label)
                );
                self.mapped_resources
                    .push(format!("aws_db_subnet_group.{ident}_subnets"));
            }
            "aws_elasticache_replication_group" => {
                let _ = writeln!(
                    self.main_tf,
                    "  replication_group_id = \"${{var.project_name}}-{ident}\"\n  description          = \"{}\"\n  engine               = \"redis\"\n  node_type            = \"cache.t4g.micro\"\n  num_cache_clusters   = 2",
                    escape_hcl(&node.label)
                );
            }
            "aws_iam_role" => {
                let _ = writeln!(
                    self.main_tf,
                    "  name = \"${{var.project_name}}-{ident}\"\n  assume_role_policy = jsonencode({{\n    Version = \"2012-10-17\"\n    Statement = [{{\n      Effect    = \"Allow\"\n      Action    = \"sts:AssumeRole\"\n      Principal = {{ Service = \"ec2.amazonaws.com\" }}\n    }}]\n  }})"
                );
            }
            "aws_wafv2_web_acl" => {
                let _ = writeln!(
                    self.main_tf,
                    "  name  = \"${{var.project_name}}-{ident}\"\n  scope = \"CLOUDFRONT\"\n  default_action {{\n    allow {{}}\n  }}\n  visibility_config {{\n    cloudwatch_metrics_enabled = true\n    metric_name                = \"{ident}\"\n    sampled_requests_enabled   = true\n  }}"
                );
            }
            "aws_cloudwatch_log_group" => {
                let _ = writeln!(
                    self.main_tf,
                    "  name              = \"/prompt2aws/${{var.project_name}}/{ident}\"\n  retention_in_days = 30"
                );
            }
            _ => return false,
        }
        true
    }
}

pub(crate) fn build_file_header(
    canonical: &ArchitectureDocument,
    page: &ArchitecturePage,
    topo_fp: &str,
) -> String {
    format!(
        "# Generated by {IAC_GENERATOR_VERSION} (offline deterministic baseline)\n\
         # Document: {} (revision {}, page '{}')\n\
         # Topology fingerprint: {topo_fp}\n\
         # IMPORTANT: Review carefully and run `terraform plan` before any manual apply.\n\n",
        canonical.meta.id, canonical.document_revision, page.id
    )
}

pub(crate) fn emit_providers_tf(header: &str, provider_ver: &str) -> String {
    format!(
        "{header}terraform {{\n  required_version = \">= 1.6.0\"\n  required_providers {{\n    aws = {{\n      source  = \"hashicorp/aws\"\n      version = \"{}\"\n    }}\n  }}\n}}\n\nprovider \"aws\" {{\n  region = var.aws_region\n}}\n",
        escape_hcl(provider_ver)
    )
}

pub(crate) fn emit_variables_tf(
    header: &str,
    canonical: &ArchitectureDocument,
    default_region: &str,
) -> String {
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
    variables_tf
}

fn append_custom_args_and_deps(main_tf: &mut String, node: &Node, deps: Option<&BTreeSet<String>>) {
    if let Some(slot) = node.iac.as_ref() {
        for (k, v) in &slot.custom_args {
            let _ = writeln!(main_tf, "  {} = {}", hcl_ident(k), json_to_hcl_literal(v));
        }
    }
    if let Some(deps) = deps {
        let list: Vec<&str> = deps.iter().map(String::as_str).collect();
        if !list.is_empty() {
            let _ = writeln!(main_tf, "  depends_on = [{}]", list.join(", "));
        }
    }
}

fn format_subnet_list(preferred: &[String], fallback: &[String]) -> String {
    if !preferred.is_empty() {
        format!("[{}]", preferred.join(", "))
    } else if !fallback.is_empty() {
        format!("[{}]", fallback.join(", "))
    } else {
        "[]".to_string()
    }
}

pub(crate) fn hcl_ident(raw: &str) -> String {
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

pub(crate) fn escape_hcl(raw: &str) -> String {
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

pub(crate) fn json_to_hcl_literal(val: &serde_json::Value) -> String {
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
