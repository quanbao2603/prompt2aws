//! Static gallery presentation metadata for all 50 non-blank canonical AWS templates.

pub(super) struct GalleryMeta {
    pub(super) category: &'static str,
    pub(super) level: u8,
    pub(super) title_override: Option<&'static str>,
    pub(super) subtitle_override: Option<&'static str>,
}

const fn meta(
    category: &'static str,
    level: u8,
    title_override: Option<&'static str>,
    subtitle_override: Option<&'static str>,
) -> GalleryMeta {
    GalleryMeta {
        category,
        level,
        title_override,
        subtitle_override,
    }
}

/// Static gallery metadata for all 50 non-blank canonical AWS templates (10 per category).
pub(super) fn gallery_meta(key: &str) -> GalleryMeta {
    match key {
        // === Web & App (10) ===
        "aws_static_website" => meta(
            "Web & App",
            1,
            None,
            Some("S3 + CloudFront + Route 53 with ACM TLS & WAF."),
        ),
        "aws_ec2_web_rds" => meta(
            "Web & App",
            1,
            None,
            Some("VPC + ALB + EC2 Auto Scaling + Multi-AZ RDS."),
        ),
        "aws_amplify_fullstack" => meta(
            "Web & App",
            1,
            None,
            Some("Amplify + Cognito + AppSync + DynamoDB + S3."),
        ),
        "aws_app_runner_web" => meta(
            "Web & App",
            2,
            None,
            Some("App Runner + ECR + private RDS + Secrets."),
        ),
        "ha_three_tier" => meta(
            "Web & App",
            2,
            Some("3-Tier HA Web App (ALB + ECS + RDS)"),
            Some("CloudFront + WAF + ALB + Fargate + RDS + Redis."),
        ),
        "aws_appsync_graphql_api" => meta(
            "Web & App",
            2,
            None,
            Some("CloudFront + AppSync + Cognito + Lambda + OpenSearch."),
        ),
        "aws_ec2_efs_cms" => meta(
            "Web & App",
            2,
            None,
            Some("CloudFront + ALB + EC2 + EFS + RDS + ElastiCache."),
        ),
        "aws_documentdb_web_app" => meta(
            "Web & App",
            2,
            None,
            Some("CloudFront + ALB + ECS + DocumentDB + Redis."),
        ),
        "aws_global_accelerator_app" => meta(
            "Web & App",
            3,
            None,
            Some("Global Accelerator + dual-region ALB + ECS + Aurora."),
        ),
        "aws_gamelift_multiplayer" => meta(
            "Web & App",
            3,
            None,
            Some("GameLift + Cognito + Lambda + DynamoDB + Redis."),
        ),

        // === Serverless (10) ===
        "aws_serverless_api" => meta(
            "Serverless",
            1,
            None,
            Some("Cognito + API Gateway + Lambda + DynamoDB + CW."),
        ),
        "shorthand_single_page" => meta(
            "Serverless",
            1,
            Some("Minimal Single-Page Starter"),
            Some("Compact API Gateway + Lambda quick starter."),
        ),
        "logical_architecture" => meta(
            "Serverless",
            1,
            Some("Serverless Logical Architecture"),
            Some("Logical order platform with API, queue, ledger."),
        ),
        "aws_s3_thumbnail_pipeline" => meta(
            "Serverless",
            1,
            None,
            Some("S3 upload -> Lambda resize -> S3 + SQS DLQ."),
        ),
        "aws_ses_email_notifications" => meta(
            "Serverless",
            2,
            None,
            Some("API GW + SQS + Lambda + Amazon SES + SNS."),
        ),
        "event_driven_eda" => meta(
            "Serverless",
            2,
            Some("AWS Event-Driven Architecture"),
            Some("API GW + EventBridge + SQS + SNS + Lambda + DDB."),
        ),
        "aws_webhook_ingestion" => meta(
            "Serverless",
            2,
            None,
            Some("CloudFront + WAF + API GW + SQS + Lambda + EB."),
        ),
        "aws_scheduled_cron_jobs" => meta(
            "Serverless",
            2,
            None,
            Some("EventBridge + Step Functions + Lambda cron ETL."),
        ),
        "aws_step_functions_saga" => meta(
            "Serverless",
            3,
            None,
            Some("Step Functions saga + Lambda + DynamoDB + SQS."),
        ),
        "aws_serverless_cqrs" => meta(
            "Serverless",
            3,
            None,
            Some("CQRS with Lambda + DynamoDB + EventBridge + OpenSearch."),
        ),

        // === Containers (10) ===
        "aws_ecs_scheduled_worker" => meta(
            "Containers",
            1,
            None,
            Some("EventBridge + ECS Fargate batch + ECR + S3."),
        ),
        "aws_fargate_queue_worker" => meta(
            "Containers",
            1,
            None,
            Some("SQS -> ECS Fargate worker -> DynamoDB + ECR."),
        ),
        "aws_ecs_fargate_app" => meta(
            "Containers",
            2,
            None,
            Some("ALB + ECS Fargate + ECR + Aurora + Secrets."),
        ),
        "aws_cicd_container_pipeline" => meta(
            "Containers",
            2,
            None,
            Some("CodeCommit + CodePipeline + CodeBuild + ECR."),
        ),
        "aws_ecs_blue_green_deploy" => meta(
            "Containers",
            2,
            None,
            Some("CodePipeline + CodeDeploy blue/green + ALB + ECS."),
        ),
        "aws_ecs_efs_shared_storage" => meta(
            "Containers",
            2,
            None,
            Some("ALB + ECS Fargate + shared EFS + RDS + Backup."),
        ),
        "aws_batch_hpc_containers" => meta(
            "Containers",
            2,
            None,
            Some("Step Functions + AWS Batch + ECR + S3 + EFS."),
        ),
        "aws_eks_microservices" => meta(
            "Containers",
            3,
            None,
            Some("EKS + ALB + VPC Lattice + Redis + Aurora + KMS."),
        ),
        "aws_eks_observability_mesh" => meta(
            "Containers",
            3,
            None,
            Some("EKS + VPC Lattice + X-Ray + CloudWatch + Grafana."),
        ),
        "aws_eks_gitops_security" => meta(
            "Containers",
            3,
            None,
            Some("GitOps EKS + Inspector CVE scan + KMS + GuardDuty."),
        ),

        // === Data & AI (10) ===
        "aws_redshift_bi_warehouse" => meta(
            "Data & AI",
            1,
            None,
            Some("S3 + Glue + Redshift + Amazon Quick + KMS."),
        ),
        "aws_data_lake" => meta(
            "Data & AI",
            2,
            None,
            Some("S3 + Glue ETL + Lake Formation + Athena + BI."),
        ),
        "aws_realtime_streaming" => meta(
            "Data & AI",
            2,
            None,
            Some("Kinesis + Firehose + Lambda + S3 + OpenSearch."),
        ),
        "aws_iot_telemetry" => meta(
            "Data & AI",
            2,
            None,
            Some("IoT Core + Timestream + S3 + Grafana + SNS."),
        ),
        "aws_msk_kafka_analytics" => meta(
            "Data & AI",
            2,
            None,
            Some("Amazon MSK + Firehose + Lambda + OpenSearch + Redshift."),
        ),
        "aws_emr_spark_lakehouse" => meta(
            "Data & AI",
            2,
            None,
            Some("Step Functions + EMR Spark + S3 + Glue + Athena."),
        ),
        "aws_bedrock_rag_genai" => meta(
            "Data & AI",
            3,
            None,
            Some("Cognito + Lambda + Bedrock + OpenSearch RAG."),
        ),
        "aws_ml_training_pipeline" => meta(
            "Data & AI",
            3,
            None,
            Some("Step Functions + Glue + ECR + SageMaker + KMS."),
        ),
        "serverless_incident_remediation" => meta(
            "Data & AI",
            3,
            None,
            Some("CloudWatch + EventBridge + Lambda + SSM + Bedrock."),
        ),
        "aws_digital_twin_iot" => meta(
            "Data & AI",
            3,
            None,
            Some("IoT SiteWise + TwinMaker + Timestream + Bedrock."),
        ),

        // === Enterprise (10) ===
        "aws_sftp_file_transfer" => meta(
            "Enterprise",
            1,
            None,
            Some("Transfer Family SFTP + Route 53 + S3 + KMS."),
        ),
        "aws_centralized_backup" => meta(
            "Enterprise",
            1,
            None,
            Some("AWS Backup across EC2, RDS, EFS, S3 + KMS + SNS."),
        ),
        "aws_database_migration_dms" => meta(
            "Enterprise",
            2,
            None,
            Some("AWS DMS replication -> Aurora + S3 + Secrets."),
        ),
        "aws_hybrid_transit_network" => meta(
            "Enterprise",
            2,
            None,
            Some("Direct Connect + Transit Gateway + Network Firewall."),
        ),
        "aws_privatelink_saas_provider" => meta(
            "Enterprise",
            2,
            None,
            Some("PrivateLink + WAF + ALB + ECS + Aurora + KMS."),
        ),
        "aws_saas_appflow_integration" => meta(
            "Enterprise",
            2,
            None,
            Some("AppFlow + DataSync + S3 + EventBridge + Redshift."),
        ),
        "aws_secops_hub_compliance" => meta(
            "Enterprise",
            3,
            None,
            Some("GuardDuty + Inspector + Macie + Security Hub + Chatbot."),
        ),
        "aws_multi_region_dr" => meta(
            "Enterprise",
            3,
            None,
            Some("Route 53 failover us-east-1 / us-west-2 + CRR."),
        ),
        "aws_security_landing_zone" => meta(
            "Enterprise",
            3,
            None,
            Some("Organizations + CloudTrail + Config + GuardDuty."),
        ),
        "aws_workload_discovery" => meta(
            "Enterprise",
            3,
            Some("AWS Workload (VPC + ALB + ECS + RDS)"),
            Some("Full production discovery across 27 AWS resources."),
        ),

        _ => meta("Web & App", 2, None, None),
    }
}
