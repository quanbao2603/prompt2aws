use std::collections::BTreeSet;
use std::fmt::Write as _;

use p2a_schema::Node;

use crate::hygiene::redact_untrusted_text;

pub(super) fn emit_cdk_node_construct(
    body: &mut String,
    node: &Node,
    tf_type: &str,
    var: &str,
    vpc_var: Option<&str>,
    imports: &mut BTreeSet<&'static str>,
    mapped_resources: &mut Vec<String>,
) {
    let lid = pascal_ident(&node.id, "Resource");
    match tf_type {
        "aws_s3_bucket" => {
            imports.insert("aws_s3 as s3");
            let _ = writeln!(body, "    const {var} = new s3.Bucket(this, '{lid}', {{ blockPublicAccess: s3.BlockPublicAccess.BLOCK_ALL, encryption: s3.BucketEncryption.S3_MANAGED, enforceSSL: true }});");
            mapped_resources.push(format!("cdk:s3.Bucket.{}", node.id));
        }
        "aws_dynamodb_table" => {
            imports.insert("aws_dynamodb as dynamodb");
            let _ = writeln!(body, "    const {var} = new dynamodb.Table(this, '{lid}', {{ partitionKey: {{ name: 'id', type: dynamodb.AttributeType.STRING }}, billingMode: dynamodb.BillingMode.PAY_PER_REQUEST, encryption: dynamodb.TableEncryption.AWS_MANAGED }});");
            mapped_resources.push(format!("cdk:dynamodb.Table.{}", node.id));
        }
        "aws_lambda_function" => {
            imports.insert("aws_lambda as lambda");
            let vpc_prop = vpc_var.map(|v| format!(", vpc: {v}")).unwrap_or_default();
            let _ = writeln!(body, "    const {var} = new lambda.Function(this, '{lid}', {{ runtime: lambda.Runtime.PROVIDED_AL2023, handler: 'bootstrap', code: lambda.Code.fromInline('handler'){vpc_prop} }});");
            mapped_resources.push(format!("cdk:lambda.Function.{}", node.id));
        }
        "aws_ecs_cluster" | "aws_ecs_service" | "aws_ecs_task_definition" => {
            imports.insert("aws_ecs as ecs");
            let vpc_prop = vpc_var
                .map(|v| format!(" {{ vpc: {v} }}"))
                .unwrap_or_else(|| " {}".to_string());
            let _ = writeln!(
                body,
                "    const {var} = new ecs.Cluster(this, '{lid}',{vpc_prop});"
            );
            mapped_resources.push(format!("cdk:ecs.Cluster.{}", node.id));
        }
        "aws_db_instance" | "aws_rds_cluster" => {
            if let Some(v) = vpc_var {
                imports.insert("aws_ec2 as ec2");
                imports.insert("aws_rds as rds");
                let _ = writeln!(body, "    const {var} = new rds.DatabaseInstance(this, '{lid}', {{ engine: rds.DatabaseInstanceEngine.postgres({{ version: rds.PostgresEngineVersion.VER_16 }}), vpc: {v}, vpcSubnets: {{ subnetType: ec2.SubnetType.PRIVATE_WITH_EGRESS }}, storageEncrypted: true, multiAz: true, publiclyAccessible: false }});");
            } else {
                let _ = writeln!(body, "    const {var} = new cdk.CfnResource(this, '{lid}', {{ type: 'AWS::RDS::DBInstance' }});");
            }
            mapped_resources.push(format!("cdk:rds.DatabaseInstance.{}", node.id));
        }
        "aws_lb" => {
            if let Some(v) = vpc_var {
                imports.insert("aws_elasticloadbalancingv2 as elbv2");
                let _ = writeln!(body, "    const {var} = new elbv2.ApplicationLoadBalancer(this, '{lid}', {{ vpc: {v}, internetFacing: true }});");
            } else {
                let _ = writeln!(body, "    const {var} = new cdk.CfnResource(this, '{lid}', {{ type: 'AWS::ElasticLoadBalancingV2::LoadBalancer' }});");
            }
            mapped_resources.push(format!("cdk:elbv2.ApplicationLoadBalancer.{}", node.id));
        }
        "aws_sqs_queue" => {
            imports.insert("aws_sqs as sqs");
            let _ = writeln!(
                body,
                "    const {var} = new sqs.Queue(this, '{lid}', {{ enforceSSL: true }});"
            );
            mapped_resources.push(format!("cdk:sqs.Queue.{}", node.id));
        }
        "aws_sns_topic" => {
            imports.insert("aws_sns as sns");
            let _ = writeln!(body, "    const {var} = new sns.Topic(this, '{lid}');");
            mapped_resources.push(format!("cdk:sns.Topic.{}", node.id));
        }
        "aws_cloudwatch_log_group" => {
            imports.insert("aws_logs as logs");
            let _ = writeln!(body, "    const {var} = new logs.LogGroup(this, '{lid}', {{ retention: logs.RetentionDays.ONE_MONTH }});");
            mapped_resources.push(format!("cdk:logs.LogGroup.{}", node.id));
        }
        other => {
            let _ = writeln!(
                body,
                "    // Service '{other}' ({})\n    const {var} = new cdk.CfnResource(this, '{lid}', {{ type: 'AWS::CloudFormation::WaitConditionHandle' }});",
                sanitize_ts_string(&redact_untrusted_text(&node.label))
            );
            mapped_resources.push(format!("cdk:CfnResource.{}", node.id));
        }
    }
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
