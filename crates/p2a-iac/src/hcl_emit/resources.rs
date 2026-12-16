use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use p2a_schema::{ArchitecturePage, Node};

use super::{escape_hcl, format_subnet_list, MainTfEmitter, SubnetRefs};
use crate::descriptors::{by_tf_type, AwsResourceKey, HclResourceTemplate};
use crate::hygiene::redact_untrusted_text;
use crate::model_helpers::node_bool_arg;

pub(super) struct HclResourceCtx<'a> {
    pub(super) page: &'a ArchitecturePage,
    pub(super) node_tf_type: &'a BTreeMap<String, String>,
    pub(super) tf_type: &'a str,
    pub(super) ident: &'a str,
    pub(super) node: &'a Node,
    pub(super) vpc_ref: Option<&'a str>,
    pub(super) subnets: &'a SubnetRefs,
}

impl MainTfEmitter {
    pub(super) fn emit_resource_body(
        &mut self,
        ctx: &HclResourceCtx<'_>,
        companion_hcl: &mut String,
    ) -> BTreeSet<&'static str> {
        let mut skip_args = BTreeSet::new();
        let tmpl = by_tf_type(ctx.tf_type)
            .map(|d| d.default_resource_props.hcl)
            .unwrap_or(HclResourceTemplate::PlaceholderComment);

        match tmpl {
            HclResourceTemplate::S3Bucket => {
                self.emit_s3_bucket_with_pab(ctx.ident, ctx.node, companion_hcl, &mut skip_args);
            }
            HclResourceTemplate::NamedProjectResource => {
                let _ = writeln!(
                    self.main_tf,
                    "  name = \"${{var.project_name}}-{}\"",
                    ctx.ident
                );
            }
            HclResourceTemplate::EcsOrEksContainer => {
                self.emit_ecs_eks_body(ctx, companion_hcl, &mut skip_args);
            }
            HclResourceTemplate::LambdaFunction => {
                let _ = writeln!(
                    self.main_tf,
                    "  function_name = \"${{var.project_name}}-{}\"\n  runtime       = \"provided.al2023\"\n  handler       = \"bootstrap\"\n  role          = \"<attach-iam-role-arn>\"",
                    ctx.ident
                );
            }
            HclResourceTemplate::Ec2Instance => {
                let _ = writeln!(
                    self.main_tf,
                    "  ami           = \"<attach-ami-id>\"\n  instance_type = \"t3.medium\""
                );
            }
            HclResourceTemplate::LoadBalancer => {
                self.emit_load_balancer_body(ctx, companion_hcl);
            }
            HclResourceTemplate::CloudFrontDistribution => {
                self.emit_cloudfront_body(ctx, companion_hcl, &mut skip_args);
            }
            HclResourceTemplate::ApiGatewayV2 => {
                self.emit_apigateway_body(ctx, companion_hcl, &mut skip_args);
            }
            HclResourceTemplate::InternetGateway => {
                let igw_vpc = ctx.vpc_ref.unwrap_or("\"<attach-vpc-id>\"");
                let _ = writeln!(self.main_tf, "  vpc_id = {igw_vpc}");
            }
            HclResourceTemplate::NatGateway => {
                let nat_subnet = ctx
                    .subnets
                    .public
                    .first()
                    .or(ctx.subnets.all.first())
                    .map(String::as_str)
                    .unwrap_or("\"<attach-public-subnet-id>\"");
                let _ = writeln!(
                    self.main_tf,
                    "  allocation_id = \"<attach-eip-allocation-id>\"\n  subnet_id     = {nat_subnet}"
                );
            }
            HclResourceTemplate::Route53Zone => {
                let _ = writeln!(self.main_tf, "  name = \"example.internal\"");
            }
            HclResourceTemplate::DynamoDbTable => {
                let _ = writeln!(
                    self.main_tf,
                    "  name         = \"${{var.project_name}}-{}\"\n  billing_mode = \"PAY_PER_REQUEST\"\n  hash_key     = \"id\"\n  attribute {{\n    name = \"id\"\n    type = \"S\"\n  }}",
                    ctx.ident
                );
            }
            HclResourceTemplate::RdsDbInstance => {
                self.emit_rds_instance_body(ctx, companion_hcl);
            }
            HclResourceTemplate::ElastiCacheReplicationGroup => {
                let safe_label = redact_untrusted_text(&ctx.node.label);
                let _ = writeln!(
                    self.main_tf,
                    "  replication_group_id = \"${{var.project_name}}-{}\"\n  description          = \"{}\"\n  engine               = \"redis\"\n  node_type            = \"cache.t4g.micro\"\n  num_cache_clusters   = 2",
                    ctx.ident,
                    escape_hcl(&safe_label)
                );
            }
            HclResourceTemplate::IamRole => {
                let _ = writeln!(
                    self.main_tf,
                    "  name = \"${{var.project_name}}-{}\"\n  assume_role_policy = jsonencode({{\n    Version = \"2012-10-17\"\n    Statement = [{{\n      Effect    = \"Allow\"\n      Action    = \"sts:AssumeRole\"\n      Principal = {{ Service = \"ec2.amazonaws.com\" }}\n    }}]\n  }})",
                    ctx.ident
                );
            }
            HclResourceTemplate::WafV2WebAcl => {
                let _ = writeln!(
                    self.main_tf,
                    "  name  = \"${{var.project_name}}-{}\"\n  scope = \"CLOUDFRONT\"\n  default_action {{\n    allow {{}}\n  }}\n  visibility_config {{\n    cloudwatch_metrics_enabled = true\n    metric_name                = \"{}\"\n    sampled_requests_enabled   = true\n  }}",
                    ctx.ident, ctx.ident
                );
            }
            HclResourceTemplate::EventRule
            | HclResourceTemplate::MetricAlarm
            | HclResourceTemplate::LogGroup
            | HclResourceTemplate::SsmParameter => {
                self.emit_serverless_body(ctx, tmpl, companion_hcl, &mut skip_args);
            }
            HclResourceTemplate::PlaceholderComment => {
                let _ = writeln!(
                    self.main_tf,
                    "  # Configure provider-specific arguments before `terraform plan`"
                );
            }
        }
        skip_args
    }

    fn emit_load_balancer_body(&mut self, ctx: &HclResourceCtx<'_>, companion_hcl: &mut String) {
        let safe_label = redact_untrusted_text(&ctx.node.label);
        let lb_type = if ctx.node.label.to_ascii_lowercase().contains("network")
            || ctx.node.id.to_ascii_lowercase().contains("nlb")
        {
            "network"
        } else {
            "application"
        };
        let lb_subnets = format_subnet_list(&ctx.subnets.public, &ctx.subnets.all);
        let _ = writeln!(
            self.main_tf,
            "  name               = \"${{var.project_name}}-{}\"\n  internal           = false\n  load_balancer_type = \"{lb_type}\"\n  subnets            = {lb_subnets}",
            ctx.ident
        );
        let tg_vpc = ctx.vpc_ref.unwrap_or("\"<attach-vpc-id>\"");
        let tg_proto = if lb_type == "network" { "TCP" } else { "HTTP" };
        let tg_tf = AwsResourceKey::LbTargetGroup.tf_type();
        let _ = writeln!(
            companion_hcl,
            "resource \"{tg_tf}\" \"{}_tg\" {{\n  name     = \"${{var.project_name}}-{}-tg\"\n  port     = 80\n  protocol = \"{tg_proto}\"\n  vpc_id   = {tg_vpc}\n  tags = {{\n    Name      = \"{} Target Group\"\n    ManagedBy = \"prompt2aws\"\n  }}\n}}\n",
            ctx.ident,
            ctx.ident,
            escape_hcl(&safe_label)
        );
        self.mapped_resources
            .push(format!("{tg_tf}.{}_tg", ctx.ident));
    }

    fn emit_rds_instance_body(&mut self, ctx: &HclResourceCtx<'_>, companion_hcl: &mut String) {
        let safe_label = redact_untrusted_text(&ctx.node.label);
        let db_subnets = format_subnet_list(&ctx.subnets.private, &ctx.subnets.all);
        let sub_grp_tf = AwsResourceKey::DbSubnetGroup.tf_type();
        let _ = writeln!(
            self.main_tf,
            "  identifier                  = \"${{var.project_name}}-{}\"\n  engine                      = \"postgres\"\n  instance_class              = \"db.t4g.medium\"\n  allocated_storage           = 20\n  manage_master_user_password = true\n  username                    = \"dbadmin\"\n  db_subnet_group_name        = {sub_grp_tf}.{}_subnets.name\n  skip_final_snapshot         = true",
            ctx.ident, ctx.ident
        );
        let _ = writeln!(
            companion_hcl,
            "resource \"{sub_grp_tf}\" \"{}_subnets\" {{\n  name       = \"${{var.project_name}}-{}-subnets\"\n  subnet_ids = {db_subnets}\n  tags = {{\n    Name      = \"{} DB Subnets\"\n    ManagedBy = \"prompt2aws\"\n  }}\n}}\n",
            ctx.ident,
            ctx.ident,
            escape_hcl(&safe_label)
        );
        self.mapped_resources
            .push(format!("{sub_grp_tf}.{}_subnets", ctx.ident));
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
            let s3_tf = AwsResourceKey::S3Bucket.tf_type();
            let pab_tf = AwsResourceKey::S3BucketPublicAccessBlock.tf_type();
            let pab_ident = format!("{ident}_pab");
            let _ = writeln!(
                companion_hcl,
                "resource \"{pab_tf}\" \"{pab_ident}\" {{\n  bucket                  = {s3_tf}.{ident}.id\n  block_public_acls       = true\n  block_public_policy     = true\n  ignore_public_acls      = true\n  restrict_public_buckets = true\n}}\n"
            );
            self.mapped_resources.push(format!("{pab_tf}.{pab_ident}"));
        }
    }
}
