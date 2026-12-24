//! Canonical embedded AWS sample templates shared by Server, CLI, MCP, and Local Web (`P1-3`).
//!
//! Matches 100% of the canonical sample IDs, aliases, and YAML payloads. Pure core (zero OS, network,
//! or runtime dependencies).

pub const SAMPLE_AWS_WORKLOAD: &str =
    include_str!("../../../fixtures/schema/aws-workload-discovery.p2a.yaml");
pub const SAMPLE_LOGICAL_ARCH: &str =
    include_str!("../../../fixtures/schema/logical-architecture.p2a.yaml");
pub const SAMPLE_SHORTHAND: &str =
    include_str!("../../../fixtures/schema/shorthand-single-page.p2a.yaml");
pub const SAMPLE_SERVERLESS_REMEDIATION: &str =
    include_str!("../../../fixtures/schema/serverless_incident_remediation.p2a.yaml");
pub const SAMPLE_HA_THREE_TIER: &str = include_str!("../data/templates/ha_three_tier.p2a.yaml");
pub const SAMPLE_EVENT_DRIVEN: &str = include_str!("../data/templates/event_driven_eda.p2a.yaml");
pub const SAMPLE_AWS_STATIC_WEBSITE: &str =
    include_str!("../data/templates/aws_static_website.p2a.yaml");
pub const SAMPLE_AWS_SERVERLESS_API: &str =
    include_str!("../data/templates/aws_serverless_api.p2a.yaml");
pub const SAMPLE_AWS_EC2_WEB_RDS: &str = include_str!("../data/templates/aws_ec2_web_rds.p2a.yaml");
pub const SAMPLE_AWS_ECS_FARGATE_APP: &str =
    include_str!("../data/templates/aws_ecs_fargate_app.p2a.yaml");
pub const SAMPLE_AWS_CICD_CONTAINER_PIPELINE: &str =
    include_str!("../data/templates/aws_cicd_container_pipeline.p2a.yaml");
pub const SAMPLE_AWS_DATA_LAKE: &str = include_str!("../data/templates/aws_data_lake.p2a.yaml");
pub const SAMPLE_AWS_REALTIME_STREAMING: &str =
    include_str!("../data/templates/aws_realtime_streaming.p2a.yaml");
pub const SAMPLE_AWS_IOT_TELEMETRY: &str =
    include_str!("../data/templates/aws_iot_telemetry.p2a.yaml");
pub const SAMPLE_AWS_EKS_MICROSERVICES: &str =
    include_str!("../data/templates/aws_eks_microservices.p2a.yaml");
pub const SAMPLE_AWS_STEP_FUNCTIONS_SAGA: &str =
    include_str!("../data/templates/aws_step_functions_saga.p2a.yaml");
pub const SAMPLE_AWS_BEDROCK_RAG_GENAI: &str =
    include_str!("../data/templates/aws_bedrock_rag_genai.p2a.yaml");
pub const SAMPLE_AWS_ML_TRAINING_PIPELINE: &str =
    include_str!("../data/templates/aws_ml_training_pipeline.p2a.yaml");
pub const SAMPLE_AWS_MULTI_REGION_DR: &str =
    include_str!("../data/templates/aws_multi_region_dr.p2a.yaml");
pub const SAMPLE_AWS_SECURITY_LANDING_ZONE: &str =
    include_str!("../data/templates/aws_security_landing_zone.p2a.yaml");
pub const SAMPLE_AWS_AMPLIFY_FULLSTACK: &str =
    include_str!("../data/templates/aws_amplify_fullstack.p2a.yaml");
pub const SAMPLE_AWS_APP_RUNNER_WEB: &str =
    include_str!("../data/templates/aws_app_runner_web.p2a.yaml");
pub const SAMPLE_AWS_APPSYNC_GRAPHQL_API: &str =
    include_str!("../data/templates/aws_appsync_graphql_api.p2a.yaml");
pub const SAMPLE_AWS_EC2_EFS_CMS: &str = include_str!("../data/templates/aws_ec2_efs_cms.p2a.yaml");
pub const SAMPLE_AWS_DOCUMENTDB_WEB_APP: &str =
    include_str!("../data/templates/aws_documentdb_web_app.p2a.yaml");
pub const SAMPLE_AWS_GLOBAL_ACCELERATOR_APP: &str =
    include_str!("../data/templates/aws_global_accelerator_app.p2a.yaml");
pub const SAMPLE_AWS_GAMELIFT_MULTIPLAYER: &str =
    include_str!("../data/templates/aws_gamelift_multiplayer.p2a.yaml");
pub const SAMPLE_AWS_S3_THUMBNAIL_PIPELINE: &str =
    include_str!("../data/templates/aws_s3_thumbnail_pipeline.p2a.yaml");
pub const SAMPLE_AWS_SES_EMAIL_NOTIFICATIONS: &str =
    include_str!("../data/templates/aws_ses_email_notifications.p2a.yaml");
pub const SAMPLE_AWS_WEBHOOK_INGESTION: &str =
    include_str!("../data/templates/aws_webhook_ingestion.p2a.yaml");
pub const SAMPLE_AWS_SCHEDULED_CRON_JOBS: &str =
    include_str!("../data/templates/aws_scheduled_cron_jobs.p2a.yaml");
pub const SAMPLE_AWS_SERVERLESS_CQRS: &str =
    include_str!("../data/templates/aws_serverless_cqrs.p2a.yaml");
pub const SAMPLE_AWS_ECS_SCHEDULED_WORKER: &str =
    include_str!("../data/templates/aws_ecs_scheduled_worker.p2a.yaml");
pub const SAMPLE_AWS_FARGATE_QUEUE_WORKER: &str =
    include_str!("../data/templates/aws_fargate_queue_worker.p2a.yaml");
pub const SAMPLE_AWS_ECS_BLUE_GREEN_DEPLOY: &str =
    include_str!("../data/templates/aws_ecs_blue_green_deploy.p2a.yaml");
pub const SAMPLE_AWS_ECS_EFS_SHARED_STORAGE: &str =
    include_str!("../data/templates/aws_ecs_efs_shared_storage.p2a.yaml");
pub const SAMPLE_AWS_BATCH_HPC_CONTAINERS: &str =
    include_str!("../data/templates/aws_batch_hpc_containers.p2a.yaml");
pub const SAMPLE_AWS_EKS_OBSERVABILITY_MESH: &str =
    include_str!("../data/templates/aws_eks_observability_mesh.p2a.yaml");
pub const SAMPLE_AWS_EKS_GITOPS_SECURITY: &str =
    include_str!("../data/templates/aws_eks_gitops_security.p2a.yaml");
pub const SAMPLE_AWS_REDSHIFT_BI_WAREHOUSE: &str =
    include_str!("../data/templates/aws_redshift_bi_warehouse.p2a.yaml");
pub const SAMPLE_AWS_MSK_KAFKA_ANALYTICS: &str =
    include_str!("../data/templates/aws_msk_kafka_analytics.p2a.yaml");
pub const SAMPLE_AWS_EMR_SPARK_LAKEHOUSE: &str =
    include_str!("../data/templates/aws_emr_spark_lakehouse.p2a.yaml");
pub const SAMPLE_AWS_DIGITAL_TWIN_IOT: &str =
    include_str!("../data/templates/aws_digital_twin_iot.p2a.yaml");
pub const SAMPLE_AWS_SFTP_FILE_TRANSFER: &str =
    include_str!("../data/templates/aws_sftp_file_transfer.p2a.yaml");
pub const SAMPLE_AWS_CENTRALIZED_BACKUP: &str =
    include_str!("../data/templates/aws_centralized_backup.p2a.yaml");
pub const SAMPLE_AWS_DATABASE_MIGRATION_DMS: &str =
    include_str!("../data/templates/aws_database_migration_dms.p2a.yaml");
pub const SAMPLE_AWS_HYBRID_TRANSIT_NETWORK: &str =
    include_str!("../data/templates/aws_hybrid_transit_network.p2a.yaml");
pub const SAMPLE_AWS_PRIVATELINK_SAAS_PROVIDER: &str =
    include_str!("../data/templates/aws_privatelink_saas_provider.p2a.yaml");
pub const SAMPLE_AWS_SAAS_APPFLOW_INTEGRATION: &str =
    include_str!("../data/templates/aws_saas_appflow_integration.p2a.yaml");
pub const SAMPLE_AWS_SECOPS_HUB_COMPLIANCE: &str =
    include_str!("../data/templates/aws_secops_hub_compliance.p2a.yaml");

pub const SAMPLE_BLANK: &str = r#"schema_version: 1
spec_revision: "1.2"
meta:
  id: "my_aws_architecture"
  title: "My AWS Architecture"
  default_region: "us-east-1"
  tags: ["aws", "user-project"]
pages:
  - id: "page_main"
    name: "Architecture"
    direction: "LR"
    profiles: ["aws"]
    topology:
      containers:
        - id: "aws_cloud"
          kind: "aws_cloud"
          label: "AWS Cloud"
      nodes: []
      edges: []
"#;

pub const CANONICAL_SAMPLE_KEYS: &[&str] = &[
    "blank",
    "aws_workload_discovery",
    "ha_three_tier",
    "event_driven_eda",
    "logical_architecture",
    "shorthand_single_page",
    "serverless_incident_remediation",
    "aws_static_website",
    "aws_serverless_api",
    "aws_ec2_web_rds",
    "aws_ecs_fargate_app",
    "aws_cicd_container_pipeline",
    "aws_data_lake",
    "aws_realtime_streaming",
    "aws_iot_telemetry",
    "aws_eks_microservices",
    "aws_step_functions_saga",
    "aws_bedrock_rag_genai",
    "aws_ml_training_pipeline",
    "aws_multi_region_dr",
    "aws_security_landing_zone",
    "aws_amplify_fullstack",
    "aws_app_runner_web",
    "aws_appsync_graphql_api",
    "aws_ec2_efs_cms",
    "aws_documentdb_web_app",
    "aws_global_accelerator_app",
    "aws_gamelift_multiplayer",
    "aws_s3_thumbnail_pipeline",
    "aws_ses_email_notifications",
    "aws_webhook_ingestion",
    "aws_scheduled_cron_jobs",
    "aws_serverless_cqrs",
    "aws_ecs_scheduled_worker",
    "aws_fargate_queue_worker",
    "aws_ecs_blue_green_deploy",
    "aws_ecs_efs_shared_storage",
    "aws_batch_hpc_containers",
    "aws_eks_observability_mesh",
    "aws_eks_gitops_security",
    "aws_redshift_bi_warehouse",
    "aws_msk_kafka_analytics",
    "aws_emr_spark_lakehouse",
    "aws_digital_twin_iot",
    "aws_sftp_file_transfer",
    "aws_centralized_backup",
    "aws_database_migration_dms",
    "aws_hybrid_transit_network",
    "aws_privatelink_saas_provider",
    "aws_saas_appflow_integration",
    "aws_secops_hub_compliance",
];

/// Metadata describing a resolved built-in AWS sample architecture template.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SampleTemplateSpec {
    pub key: &'static str,
    pub raw_yaml: &'static str,
    pub is_example: bool,
}

/// Resolves any canonical sample ID or supported alias (100% parity with workbench routes).
pub fn resolve_sample_spec(sample_id: &str) -> Option<SampleTemplateSpec> {
    let spec = |key, raw_yaml, is_example| {
        Some(SampleTemplateSpec {
            key,
            raw_yaml,
            is_example,
        })
    };
    match sample_id.trim().to_ascii_lowercase().as_str() {
        "blank" | "new" | "empty" => spec("blank", SAMPLE_BLANK, false),
        "aws_workload_discovery" | "golden1" | "aws" => {
            spec("aws_workload_discovery", SAMPLE_AWS_WORKLOAD, true)
        }
        "logical_architecture" | "golden2" | "logical" => {
            spec("logical_architecture", SAMPLE_LOGICAL_ARCH, true)
        }
        "shorthand_single_page" | "golden3" | "shorthand" => {
            spec("shorthand_single_page", SAMPLE_SHORTHAND, true)
        }
        "ha_three_tier" | "three_tier" => spec("ha_three_tier", SAMPLE_HA_THREE_TIER, true),
        "event_driven_eda" | "eda" | "event_driven" => {
            spec("event_driven_eda", SAMPLE_EVENT_DRIVEN, true)
        }
        "serverless_incident_remediation" | "serverless_remediation" | "incident_remediation" => {
            spec(
                "serverless_incident_remediation",
                SAMPLE_SERVERLESS_REMEDIATION,
                true,
            )
        }
        "aws_static_website" | "static_website" => {
            spec("aws_static_website", SAMPLE_AWS_STATIC_WEBSITE, true)
        }
        "aws_serverless_api" | "serverless_api" => {
            spec("aws_serverless_api", SAMPLE_AWS_SERVERLESS_API, true)
        }
        "aws_ec2_web_rds" | "ec2_rds" | "ec2_web_rds" => {
            spec("aws_ec2_web_rds", SAMPLE_AWS_EC2_WEB_RDS, true)
        }
        "aws_ecs_fargate_app" | "ecs_fargate" => {
            spec("aws_ecs_fargate_app", SAMPLE_AWS_ECS_FARGATE_APP, true)
        }
        "aws_cicd_container_pipeline" | "cicd_container" => spec(
            "aws_cicd_container_pipeline",
            SAMPLE_AWS_CICD_CONTAINER_PIPELINE,
            true,
        ),
        "aws_data_lake" | "data_lake" => spec("aws_data_lake", SAMPLE_AWS_DATA_LAKE, true),
        "aws_realtime_streaming" | "streaming" => spec(
            "aws_realtime_streaming",
            SAMPLE_AWS_REALTIME_STREAMING,
            true,
        ),
        "aws_iot_telemetry" | "iot_telemetry" => {
            spec("aws_iot_telemetry", SAMPLE_AWS_IOT_TELEMETRY, true)
        }
        "aws_eks_microservices" | "eks_microservices" => {
            spec("aws_eks_microservices", SAMPLE_AWS_EKS_MICROSERVICES, true)
        }
        "aws_step_functions_saga" | "step_functions_saga" => spec(
            "aws_step_functions_saga",
            SAMPLE_AWS_STEP_FUNCTIONS_SAGA,
            true,
        ),
        "aws_bedrock_rag_genai" | "bedrock_rag" => {
            spec("aws_bedrock_rag_genai", SAMPLE_AWS_BEDROCK_RAG_GENAI, true)
        }
        "aws_ml_training_pipeline" | "ml_pipeline" => spec(
            "aws_ml_training_pipeline",
            SAMPLE_AWS_ML_TRAINING_PIPELINE,
            true,
        ),
        "aws_multi_region_dr" | "multi_region_dr" => {
            spec("aws_multi_region_dr", SAMPLE_AWS_MULTI_REGION_DR, true)
        }
        "aws_security_landing_zone" | "landing_zone" => spec(
            "aws_security_landing_zone",
            SAMPLE_AWS_SECURITY_LANDING_ZONE,
            true,
        ),
        "aws_amplify_fullstack" | "amplify_fullstack" => {
            spec("aws_amplify_fullstack", SAMPLE_AWS_AMPLIFY_FULLSTACK, true)
        }
        "aws_app_runner_web" | "app_runner_web" => {
            spec("aws_app_runner_web", SAMPLE_AWS_APP_RUNNER_WEB, true)
        }
        "aws_appsync_graphql_api" | "appsync_graphql" => spec(
            "aws_appsync_graphql_api",
            SAMPLE_AWS_APPSYNC_GRAPHQL_API,
            true,
        ),
        "aws_ec2_efs_cms" | "ec2_efs_cms" => spec("aws_ec2_efs_cms", SAMPLE_AWS_EC2_EFS_CMS, true),
        "aws_documentdb_web_app" | "documentdb_web_app" => spec(
            "aws_documentdb_web_app",
            SAMPLE_AWS_DOCUMENTDB_WEB_APP,
            true,
        ),
        "aws_global_accelerator_app" | "global_accelerator" => spec(
            "aws_global_accelerator_app",
            SAMPLE_AWS_GLOBAL_ACCELERATOR_APP,
            true,
        ),
        "aws_gamelift_multiplayer" | "gamelift_multiplayer" => spec(
            "aws_gamelift_multiplayer",
            SAMPLE_AWS_GAMELIFT_MULTIPLAYER,
            true,
        ),
        "aws_s3_thumbnail_pipeline" | "thumbnail_pipeline" => spec(
            "aws_s3_thumbnail_pipeline",
            SAMPLE_AWS_S3_THUMBNAIL_PIPELINE,
            true,
        ),
        "aws_ses_email_notifications" | "ses_notifications" => spec(
            "aws_ses_email_notifications",
            SAMPLE_AWS_SES_EMAIL_NOTIFICATIONS,
            true,
        ),
        "aws_webhook_ingestion" | "webhook_ingestion" => {
            spec("aws_webhook_ingestion", SAMPLE_AWS_WEBHOOK_INGESTION, true)
        }
        "aws_scheduled_cron_jobs" | "cron_jobs" => spec(
            "aws_scheduled_cron_jobs",
            SAMPLE_AWS_SCHEDULED_CRON_JOBS,
            true,
        ),
        "aws_serverless_cqrs" | "serverless_cqrs" => {
            spec("aws_serverless_cqrs", SAMPLE_AWS_SERVERLESS_CQRS, true)
        }
        "aws_ecs_scheduled_worker" | "ecs_scheduled_worker" => spec(
            "aws_ecs_scheduled_worker",
            SAMPLE_AWS_ECS_SCHEDULED_WORKER,
            true,
        ),
        "aws_fargate_queue_worker" | "fargate_queue_worker" => spec(
            "aws_fargate_queue_worker",
            SAMPLE_AWS_FARGATE_QUEUE_WORKER,
            true,
        ),
        "aws_ecs_blue_green_deploy" | "ecs_blue_green" => spec(
            "aws_ecs_blue_green_deploy",
            SAMPLE_AWS_ECS_BLUE_GREEN_DEPLOY,
            true,
        ),
        "aws_ecs_efs_shared_storage" | "ecs_efs" => spec(
            "aws_ecs_efs_shared_storage",
            SAMPLE_AWS_ECS_EFS_SHARED_STORAGE,
            true,
        ),
        "aws_batch_hpc_containers" | "batch_hpc" => spec(
            "aws_batch_hpc_containers",
            SAMPLE_AWS_BATCH_HPC_CONTAINERS,
            true,
        ),
        "aws_eks_observability_mesh" | "eks_observability" => spec(
            "aws_eks_observability_mesh",
            SAMPLE_AWS_EKS_OBSERVABILITY_MESH,
            true,
        ),
        "aws_eks_gitops_security" | "eks_gitops_security" => spec(
            "aws_eks_gitops_security",
            SAMPLE_AWS_EKS_GITOPS_SECURITY,
            true,
        ),
        "aws_redshift_bi_warehouse" | "redshift_bi" => spec(
            "aws_redshift_bi_warehouse",
            SAMPLE_AWS_REDSHIFT_BI_WAREHOUSE,
            true,
        ),
        "aws_msk_kafka_analytics" | "msk_kafka" => spec(
            "aws_msk_kafka_analytics",
            SAMPLE_AWS_MSK_KAFKA_ANALYTICS,
            true,
        ),
        "aws_emr_spark_lakehouse" | "emr_spark" => spec(
            "aws_emr_spark_lakehouse",
            SAMPLE_AWS_EMR_SPARK_LAKEHOUSE,
            true,
        ),
        "aws_digital_twin_iot" | "digital_twin_iot" => {
            spec("aws_digital_twin_iot", SAMPLE_AWS_DIGITAL_TWIN_IOT, true)
        }
        "aws_sftp_file_transfer" | "sftp_transfer" => spec(
            "aws_sftp_file_transfer",
            SAMPLE_AWS_SFTP_FILE_TRANSFER,
            true,
        ),
        "aws_centralized_backup" | "centralized_backup" => spec(
            "aws_centralized_backup",
            SAMPLE_AWS_CENTRALIZED_BACKUP,
            true,
        ),
        "aws_database_migration_dms" | "dms_migration" => spec(
            "aws_database_migration_dms",
            SAMPLE_AWS_DATABASE_MIGRATION_DMS,
            true,
        ),
        "aws_hybrid_transit_network" | "hybrid_transit" => spec(
            "aws_hybrid_transit_network",
            SAMPLE_AWS_HYBRID_TRANSIT_NETWORK,
            true,
        ),
        "aws_privatelink_saas_provider" | "privatelink_saas" => spec(
            "aws_privatelink_saas_provider",
            SAMPLE_AWS_PRIVATELINK_SAAS_PROVIDER,
            true,
        ),
        "aws_saas_appflow_integration" | "saas_appflow" => spec(
            "aws_saas_appflow_integration",
            SAMPLE_AWS_SAAS_APPFLOW_INTEGRATION,
            true,
        ),
        "aws_secops_hub_compliance" | "secops_hub" => spec(
            "aws_secops_hub_compliance",
            SAMPLE_AWS_SECOPS_HUB_COMPLIANCE,
            true,
        ),
        _ => None,
    }
}

/// Infers the source example key for an existing document (via `sample:<key>` tag or ID prefix).
pub fn infer_sample_key_from_doc(doc: &p2a_schema::ArchitectureDocument) -> Option<String> {
    for tag in &doc.meta.tags {
        if let Some(key) = tag.strip_prefix("sample:") {
            if resolve_sample_spec(key).is_some() {
                return Some(key.to_string());
            }
        }
    }
    if doc.meta.id.starts_with("golden_aws_workload_discovery") {
        return Some("aws_workload_discovery".to_string());
    }
    if doc.meta.id.starts_with("golden_logical_architecture")
        || doc.meta.id.starts_with("golden_logical_order_platform")
    {
        return Some("logical_architecture".to_string());
    }
    if doc.meta.id.starts_with("golden_shorthand")
        || doc.meta.id.starts_with("shorthand_serverless_api")
    {
        return Some("shorthand_single_page".to_string());
    }
    if doc.meta.id.starts_with("serverless_incident_remediation") {
        return Some("serverless_incident_remediation".to_string());
    }
    if let Some(rest) = doc.meta.id.strip_prefix("sample_") {
        if resolve_sample_spec(rest).is_some() {
            return Some(rest.to_string());
        }
    }
    None
}

pub(crate) fn ensure_example_tags(doc: &mut p2a_schema::ArchitectureDocument, sample_key: &str) {
    if !doc.meta.tags.iter().any(|t| t == "p2a-example") {
        doc.meta.tags.push("p2a-example".to_string());
    }
    let sample_tag = format!("sample:{sample_key}");
    if !doc.meta.tags.iter().any(|t| t == &sample_tag) {
        doc.meta.tags.push(sample_tag);
    }
}
