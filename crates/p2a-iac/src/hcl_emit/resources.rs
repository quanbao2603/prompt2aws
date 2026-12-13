use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use p2a_schema::{ArchitecturePage, Node};

use super::{escape_hcl, format_subnet_list, node_bool_arg, MainTfEmitter, SubnetRefs};
use crate::hygiene::redact_untrusted_text;

impl MainTfEmitter {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn emit_resource_body(
        &mut self,
        page: &ArchitecturePage,
        node_tf_type: &BTreeMap<String, String>,
        tf_type: &str,
        ident: &str,
        node: &Node,
        vpc_ref: Option<&str>,
        subnets: &SubnetRefs,
        companion_hcl: &mut String,
    ) -> BTreeSet<&'static str> {
        let mut skip_args = BTreeSet::new();
        if self.emit_compute_storage_body(
            page,
            node_tf_type,
            tf_type,
            ident,
            node,
            subnets,
            companion_hcl,
            &mut skip_args,
        ) {
            return skip_args;
        }
        if self.emit_network_edge_body(
            page,
            node_tf_type,
            tf_type,
            ident,
            node,
            vpc_ref,
            subnets,
            companion_hcl,
            &mut skip_args,
        ) {
            return skip_args;
        }
        if self.emit_serverless_body(
            page,
            node_tf_type,
            tf_type,
            ident,
            node,
            companion_hcl,
            &mut skip_args,
        ) {
            return skip_args;
        }
        if self.emit_data_security_body(tf_type, ident, node, subnets, companion_hcl) {
            return skip_args;
        }
        let _ = writeln!(
            self.main_tf,
            "  # Configure provider-specific arguments before `terraform plan`"
        );
        skip_args
    }

    #[allow(clippy::too_many_arguments)]
    fn emit_compute_storage_body(
        &mut self,
        page: &ArchitecturePage,
        node_tf_type: &BTreeMap<String, String>,
        tf_type: &str,
        ident: &str,
        node: &Node,
        subnets: &SubnetRefs,
        companion_hcl: &mut String,
        skip_args: &mut BTreeSet<&'static str>,
    ) -> bool {
        match tf_type {
            "aws_s3_bucket" => {
                self.emit_s3_bucket_with_pab(ident, node, companion_hcl, skip_args);
            }
            "aws_sqs_queue"
            | "aws_sns_topic"
            | "aws_ecr_repository"
            | "aws_cognito_user_pool"
            | "aws_cloudwatch_event_bus" => {
                let _ = writeln!(self.main_tf, "  name = \"${{var.project_name}}-{ident}\"");
            }
            "aws_ecs_cluster" | "aws_ecs_service" | "aws_eks_cluster" => {
                self.emit_ecs_eks_body(
                    page,
                    node_tf_type,
                    tf_type,
                    ident,
                    node,
                    subnets,
                    companion_hcl,
                    skip_args,
                );
            }
            "aws_lambda_function" => {
                let _ = writeln!(
                    self.main_tf,
                    "  function_name = \"${{var.project_name}}-{ident}\"\n  runtime       = \"provided.al2023\"\n  handler       = \"bootstrap\"\n  role          = \"<attach-iam-role-arn>\""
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

    #[allow(clippy::too_many_arguments)]
    fn emit_network_edge_body(
        &mut self,
        page: &ArchitecturePage,
        node_tf_type: &BTreeMap<String, String>,
        tf_type: &str,
        ident: &str,
        node: &Node,
        vpc_ref: Option<&str>,
        subnets: &SubnetRefs,
        companion_hcl: &mut String,
        skip_args: &mut BTreeSet<&'static str>,
    ) -> bool {
        let safe_label = redact_untrusted_text(&node.label);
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
                    escape_hcl(&safe_label)
                );
                self.mapped_resources
                    .push(format!("aws_lb_target_group.{ident}_tg"));
            }
            "aws_cloudfront_distribution" => {
                self.emit_cloudfront_body(
                    page,
                    node_tf_type,
                    ident,
                    node,
                    companion_hcl,
                    skip_args,
                );
            }
            "aws_apigatewayv2_api" => {
                self.emit_apigateway_body(
                    page,
                    node_tf_type,
                    ident,
                    node,
                    companion_hcl,
                    skip_args,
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
        let safe_label = redact_untrusted_text(&node.label);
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
                    escape_hcl(&safe_label)
                );
                self.mapped_resources
                    .push(format!("aws_db_subnet_group.{ident}_subnets"));
            }
            "aws_elasticache_replication_group" => {
                let _ = writeln!(
                    self.main_tf,
                    "  replication_group_id = \"${{var.project_name}}-{ident}\"\n  description          = \"{}\"\n  engine               = \"redis\"\n  node_type            = \"cache.t4g.micro\"\n  num_cache_clusters   = 2",
                    escape_hcl(&safe_label)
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
            _ => return false,
        }
        true
    }

    fn emit_s3_bucket_with_pab(
        &mut self,
        ident: &str,
        node: &Node,
        companion_hcl: &mut String,
        skip_args: &mut BTreeSet<&'static str>,
    ) {
        skip_args.extend([
            "public_access_block",
            "block_public_access",
            "oac_bucket_policy",
        ]);
        let _ = writeln!(
            self.main_tf,
            "  bucket_prefix = \"${{var.project_name}}-{ident}-\""
        );
        if node_bool_arg(node, &["public_access_block", "block_public_access"]) == Some(true) {
            let pab_ident = format!("{ident}_pab");
            let _ = writeln!(
                companion_hcl,
                "resource \"aws_s3_bucket_public_access_block\" \"{pab_ident}\" {{\n  bucket                  = aws_s3_bucket.{ident}.id\n  block_public_acls       = true\n  block_public_policy     = true\n  ignore_public_acls      = true\n  restrict_public_buckets = true\n}}\n"
            );
            self.mapped_resources
                .push(format!("aws_s3_bucket_public_access_block.{pab_ident}"));
        }
    }
}
