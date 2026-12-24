//! Optional workspace `.prompt2aws/cli-config.yaml` + user `config.toml` defaults,
//! `models set-default`, and canonical `SampleKeyArg` (`C-P1-2`).
//!
//! All directory creation and atomic file writes delegate to `CliOutputWriter` / `composition.rs`
//! (Gate 4A compliant: zero `fs::write`/`create_dir`/`OpenOptions` in `commands/`).

use std::collections::BTreeSet;

use clap::{Args, ValueEnum};

use super::models_global::find_global_profile;
use crate::commands::{CliFailure, GlobalCliArgs};
use crate::composition_builders::{self, CliDbState, CliReadAccess, CliWorkspaceReadAccess as _};

pub const CLI_CONFIG_REL_PATH: &str = ".prompt2aws/cli-config.yaml";
pub const MAX_CLI_CONFIG_BYTES: usize = 16 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, ValueEnum)]
pub enum SampleKeyArg {
    #[default]
    #[value(name = "blank", alias = "new", alias = "empty")]
    Blank,
    #[value(name = "aws_workload_discovery", alias = "golden1", alias = "aws")]
    AwsWorkloadDiscovery,
    #[value(name = "ha_three_tier", alias = "three_tier")]
    HaThreeTier,
    #[value(name = "event_driven_eda", alias = "eda", alias = "event_driven")]
    EventDrivenEda,
    #[value(name = "logical_architecture", alias = "golden2", alias = "logical")]
    LogicalArchitecture,
    #[value(name = "shorthand_single_page", alias = "golden3", alias = "shorthand")]
    ShorthandSinglePage,
    #[value(
        name = "serverless_incident_remediation",
        alias = "serverless_remediation",
        alias = "incident_remediation"
    )]
    ServerlessIncidentRemediation,
    #[value(name = "aws_static_website", alias = "static_website")]
    AwsStaticWebsite,
    #[value(name = "aws_serverless_api", alias = "serverless_api")]
    AwsServerlessApi,
    #[value(name = "aws_ec2_web_rds", alias = "ec2_rds", alias = "ec2_web_rds")]
    AwsEc2WebRds,
    #[value(name = "aws_ecs_fargate_app", alias = "ecs_fargate")]
    AwsEcsFargateApp,
    #[value(name = "aws_cicd_container_pipeline", alias = "cicd_container")]
    AwsCicdContainerPipeline,
    #[value(name = "aws_data_lake", alias = "data_lake")]
    AwsDataLake,
    #[value(name = "aws_realtime_streaming", alias = "streaming")]
    AwsRealtimeStreaming,
    #[value(name = "aws_iot_telemetry", alias = "iot_telemetry")]
    AwsIotTelemetry,
    #[value(name = "aws_eks_microservices", alias = "eks_microservices")]
    AwsEksMicroservices,
    #[value(name = "aws_step_functions_saga", alias = "step_functions_saga")]
    AwsStepFunctionsSaga,
    #[value(name = "aws_bedrock_rag_genai", alias = "bedrock_rag")]
    AwsBedrockRagGenai,
    #[value(name = "aws_ml_training_pipeline", alias = "ml_pipeline")]
    AwsMlTrainingPipeline,
    #[value(name = "aws_multi_region_dr", alias = "multi_region_dr")]
    AwsMultiRegionDr,
    #[value(name = "aws_security_landing_zone", alias = "landing_zone")]
    AwsSecurityLandingZone,
    #[value(name = "aws_amplify_fullstack", alias = "amplify_fullstack")]
    AwsAmplifyFullstack,
    #[value(name = "aws_app_runner_web", alias = "app_runner_web")]
    AwsAppRunnerWeb,
    #[value(name = "aws_appsync_graphql_api", alias = "appsync_graphql")]
    AwsAppsyncGraphqlApi,
    #[value(name = "aws_ec2_efs_cms", alias = "ec2_efs_cms")]
    AwsEc2EfsCms,
    #[value(name = "aws_documentdb_web_app", alias = "documentdb_web_app")]
    AwsDocumentdbWebApp,
    #[value(name = "aws_global_accelerator_app", alias = "global_accelerator")]
    AwsGlobalAcceleratorApp,
    #[value(name = "aws_gamelift_multiplayer", alias = "gamelift_multiplayer")]
    AwsGameliftMultiplayer,
    #[value(name = "aws_s3_thumbnail_pipeline", alias = "thumbnail_pipeline")]
    AwsS3ThumbnailPipeline,
    #[value(name = "aws_ses_email_notifications", alias = "ses_notifications")]
    AwsSesEmailNotifications,
    #[value(name = "aws_webhook_ingestion", alias = "webhook_ingestion")]
    AwsWebhookIngestion,
    #[value(name = "aws_scheduled_cron_jobs", alias = "cron_jobs")]
    AwsScheduledCronJobs,
    #[value(name = "aws_serverless_cqrs", alias = "serverless_cqrs")]
    AwsServerlessCqrs,
    #[value(name = "aws_ecs_scheduled_worker", alias = "ecs_scheduled_worker")]
    AwsEcsScheduledWorker,
    #[value(name = "aws_fargate_queue_worker", alias = "fargate_queue_worker")]
    AwsFargateQueueWorker,
    #[value(name = "aws_ecs_blue_green_deploy", alias = "ecs_blue_green")]
    AwsEcsBlueGreenDeploy,
    #[value(name = "aws_ecs_efs_shared_storage", alias = "ecs_efs")]
    AwsEcsEfsSharedStorage,
    #[value(name = "aws_batch_hpc_containers", alias = "batch_hpc")]
    AwsBatchHpcContainers,
    #[value(name = "aws_eks_observability_mesh", alias = "eks_observability")]
    AwsEksObservabilityMesh,
    #[value(name = "aws_eks_gitops_security", alias = "eks_gitops_security")]
    AwsEksGitopsSecurity,
    #[value(name = "aws_redshift_bi_warehouse", alias = "redshift_bi")]
    AwsRedshiftBiWarehouse,
    #[value(name = "aws_msk_kafka_analytics", alias = "msk_kafka")]
    AwsMskKafkaAnalytics,
    #[value(name = "aws_emr_spark_lakehouse", alias = "emr_spark")]
    AwsEmrSparkLakehouse,
    #[value(name = "aws_digital_twin_iot", alias = "digital_twin_iot")]
    AwsDigitalTwinIot,
    #[value(name = "aws_sftp_file_transfer", alias = "sftp_transfer")]
    AwsSftpFileTransfer,
    #[value(name = "aws_centralized_backup", alias = "centralized_backup")]
    AwsCentralizedBackup,
    #[value(name = "aws_database_migration_dms", alias = "dms_migration")]
    AwsDatabaseMigrationDms,
    #[value(name = "aws_hybrid_transit_network", alias = "hybrid_transit")]
    AwsHybridTransitNetwork,
    #[value(name = "aws_privatelink_saas_provider", alias = "privatelink_saas")]
    AwsPrivatelinkSaasProvider,
    #[value(name = "aws_saas_appflow_integration", alias = "saas_appflow")]
    AwsSaasAppflowIntegration,
    #[value(name = "aws_secops_hub_compliance", alias = "secops_hub")]
    AwsSecopsHubCompliance,
}

impl SampleKeyArg {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Blank => "blank",
            Self::AwsWorkloadDiscovery => "aws_workload_discovery",
            Self::HaThreeTier => "ha_three_tier",
            Self::EventDrivenEda => "event_driven_eda",
            Self::LogicalArchitecture => "logical_architecture",
            Self::ShorthandSinglePage => "shorthand_single_page",
            Self::ServerlessIncidentRemediation => "serverless_incident_remediation",
            Self::AwsStaticWebsite => "aws_static_website",
            Self::AwsServerlessApi => "aws_serverless_api",
            Self::AwsEc2WebRds => "aws_ec2_web_rds",
            Self::AwsEcsFargateApp => "aws_ecs_fargate_app",
            Self::AwsCicdContainerPipeline => "aws_cicd_container_pipeline",
            Self::AwsDataLake => "aws_data_lake",
            Self::AwsRealtimeStreaming => "aws_realtime_streaming",
            Self::AwsIotTelemetry => "aws_iot_telemetry",
            Self::AwsEksMicroservices => "aws_eks_microservices",
            Self::AwsStepFunctionsSaga => "aws_step_functions_saga",
            Self::AwsBedrockRagGenai => "aws_bedrock_rag_genai",
            Self::AwsMlTrainingPipeline => "aws_ml_training_pipeline",
            Self::AwsMultiRegionDr => "aws_multi_region_dr",
            Self::AwsSecurityLandingZone => "aws_security_landing_zone",
            Self::AwsAmplifyFullstack => "aws_amplify_fullstack",
            Self::AwsAppRunnerWeb => "aws_app_runner_web",
            Self::AwsAppsyncGraphqlApi => "aws_appsync_graphql_api",
            Self::AwsEc2EfsCms => "aws_ec2_efs_cms",
            Self::AwsDocumentdbWebApp => "aws_documentdb_web_app",
            Self::AwsGlobalAcceleratorApp => "aws_global_accelerator_app",
            Self::AwsGameliftMultiplayer => "aws_gamelift_multiplayer",
            Self::AwsS3ThumbnailPipeline => "aws_s3_thumbnail_pipeline",
            Self::AwsSesEmailNotifications => "aws_ses_email_notifications",
            Self::AwsWebhookIngestion => "aws_webhook_ingestion",
            Self::AwsScheduledCronJobs => "aws_scheduled_cron_jobs",
            Self::AwsServerlessCqrs => "aws_serverless_cqrs",
            Self::AwsEcsScheduledWorker => "aws_ecs_scheduled_worker",
            Self::AwsFargateQueueWorker => "aws_fargate_queue_worker",
            Self::AwsEcsBlueGreenDeploy => "aws_ecs_blue_green_deploy",
            Self::AwsEcsEfsSharedStorage => "aws_ecs_efs_shared_storage",
            Self::AwsBatchHpcContainers => "aws_batch_hpc_containers",
            Self::AwsEksObservabilityMesh => "aws_eks_observability_mesh",
            Self::AwsEksGitopsSecurity => "aws_eks_gitops_security",
            Self::AwsRedshiftBiWarehouse => "aws_redshift_bi_warehouse",
            Self::AwsMskKafkaAnalytics => "aws_msk_kafka_analytics",
            Self::AwsEmrSparkLakehouse => "aws_emr_spark_lakehouse",
            Self::AwsDigitalTwinIot => "aws_digital_twin_iot",
            Self::AwsSftpFileTransfer => "aws_sftp_file_transfer",
            Self::AwsCentralizedBackup => "aws_centralized_backup",
            Self::AwsDatabaseMigrationDms => "aws_database_migration_dms",
            Self::AwsHybridTransitNetwork => "aws_hybrid_transit_network",
            Self::AwsPrivatelinkSaasProvider => "aws_privatelink_saas_provider",
            Self::AwsSaasAppflowIntegration => "aws_saas_appflow_integration",
            Self::AwsSecopsHubCompliance => "aws_secops_hub_compliance",
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CliDefaultsConfig {
    pub default_profile: Option<String>,
    pub default_provider: Option<String>,
    pub default_region: Option<String>,
    pub default_theme: Option<String>,
    pub default_aws_profile: Option<String>,
}

impl CliDefaultsConfig {
    fn is_empty(&self) -> bool {
        self.default_profile.is_none()
            && self.default_provider.is_none()
            && self.default_region.is_none()
            && self.default_theme.is_none()
            && self.default_aws_profile.is_none()
    }

    fn merge_from(&mut self, overlay: Self) {
        self.default_profile = overlay.default_profile.or(self.default_profile.take());
        self.default_provider = overlay.default_provider.or(self.default_provider.take());
        self.default_region = overlay.default_region.or(self.default_region.take());
        self.default_theme = overlay.default_theme.or(self.default_theme.take());
        self.default_aws_profile = overlay
            .default_aws_profile
            .or(self.default_aws_profile.take());
    }
}

fn strip_quotes(raw: &str) -> Result<String, CliFailure> {
    let t = raw.trim();
    let inner = if (t.starts_with('"') && t.ends_with('"') && t.len() >= 2)
        || (t.starts_with('\'') && t.ends_with('\'') && t.len() >= 2)
    {
        t[1..t.len() - 1].trim()
    } else {
        t
    };
    if inner.chars().any(|c| c.is_control()) {
        return Err(CliFailure::runtime(
            "CLI config value contains control characters",
        ));
    }
    Ok(inner.to_string())
}

pub(crate) fn parse_cli_config_str(
    raw: &str,
    label: &str,
) -> Result<CliDefaultsConfig, CliFailure> {
    if raw.len() > MAX_CLI_CONFIG_BYTES {
        return Err(CliFailure::runtime(format!(
            "{label} exceeds {MAX_CLI_CONFIG_BYTES} byte limit"
        )));
    }
    let mut cfg = CliDefaultsConfig::default();
    let mut seen = BTreeSet::new();
    for (idx, line) in raw.lines().enumerate() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') || trimmed == "[defaults]" {
            continue;
        }
        let (key_raw, val_raw) = trimmed
            .split_once('=')
            .or_else(|| trimmed.split_once(':'))
            .ok_or_else(|| {
                CliFailure::runtime(format!(
                    "{label} line {}: expected key: value or key = \"value\"",
                    idx + 1
                ))
            })?;
        let key = key_raw.trim();
        if !seen.insert(key.to_string()) {
            return Err(CliFailure::runtime(format!(
                "{label}: duplicate key '{key}'"
            )));
        }
        let val = strip_quotes(val_raw)?;
        let opt = (!val.is_empty() && val != "null" && val != "~").then_some(val);
        match key {
            "default_profile" => cfg.default_profile = opt,
            "default_provider" => cfg.default_provider = opt,
            "default_region" => cfg.default_region = opt,
            "default_theme" => cfg.default_theme = opt,
            "default_aws_profile" => cfg.default_aws_profile = opt,
            other => {
                return Err(CliFailure::runtime(format!(
                    "{label}: unsupported key '{other}'"
                )));
            }
        }
    }
    Ok(cfg)
}

fn render_cli_config_yaml(cfg: &CliDefaultsConfig) -> String {
    let mut out = String::new();
    for (k, v) in [
        ("default_profile", &cfg.default_profile),
        ("default_provider", &cfg.default_provider),
        ("default_region", &cfg.default_region),
        ("default_theme", &cfg.default_theme),
        ("default_aws_profile", &cfg.default_aws_profile),
    ] {
        if let Some(val) = v {
            let escaped = val.replace('\\', "\\\\").replace('"', "\\\"");
            out.push_str(&format!("{k}: \"{escaped}\"\n"));
        }
    }
    out
}

pub fn load_effective_cli_defaults(
    runtime: &dyn CliReadAccess,
) -> Result<CliDefaultsConfig, CliFailure> {
    let mut merged = CliDefaultsConfig::default();
    if let Some((path, raw)) = runtime.read_first_user_config_bounded(MAX_CLI_CONFIG_BYTES)? {
        let user_cfg = parse_cli_config_str(&raw, &path.display().to_string())?;
        merged.merge_from(user_cfg);
    }
    if let Some(ws_raw) = runtime.read_workspace_rel_bounded(
        CLI_CONFIG_REL_PATH,
        MAX_CLI_CONFIG_BYTES,
        "workspace CLI config",
    )? {
        let ws_cfg = parse_cli_config_str(&ws_raw, CLI_CONFIG_REL_PATH)?;
        merged.merge_from(ws_cfg);
    }
    Ok(merged)
}

#[derive(Debug, Args)]
pub struct SetDefaultModelArgs {
    /// Saved model profile ID to set as workspace default in `.prompt2aws/cli-config.yaml`.
    #[arg(
        value_name = "PROFILE_ID",
        required_unless_present = "clear",
        conflicts_with = "clear"
    )]
    pub profile_id: Option<String>,
    /// Clear `default_profile` from `.prompt2aws/cli-config.yaml`.
    #[arg(long, conflicts_with = "profile_id")]
    pub clear: bool,
    /// Emit machine-readable JSON output.
    #[arg(long)]
    pub json: bool,
}

fn emit_default_profile_json(
    action: &str,
    default_profile: serde_json::Value,
    config_path: Option<&std::path::Path>,
) -> Result<(), CliFailure> {
    let mut payload = serde_json::json!({
        "ok": true,
        "action": action,
        "default_profile": default_profile,
    });
    if let Some(path) = config_path {
        payload["config_path"] = serde_json::json!(path);
    }
    let pretty = serde_json::to_string_pretty(&payload)
        .map_err(|err| CliFailure::runtime(err.to_string()))?;
    println!("{pretty}");
    Ok(())
}

pub fn run_models_set_default(
    args: SetDefaultModelArgs,
    global: &GlobalCliArgs,
) -> Result<(), CliFailure> {
    let ro = composition_builders::build_read_only_runtime(global)?;
    let mut cfg = ro
        .read_workspace_rel_bounded(
            CLI_CONFIG_REL_PATH,
            MAX_CLI_CONFIG_BYTES,
            "workspace CLI config",
        )?
        .map(|raw| parse_cli_config_str(&raw, CLI_CONFIG_REL_PATH))
        .transpose()?
        .unwrap_or_default();

    if args.clear {
        let writer = composition_builders::build_output_writer(global)?;
        cfg.default_profile = None;
        if cfg.is_empty() {
            let _ = writer.remove_workspace_cli_config(CLI_CONFIG_REL_PATH)?;
        } else {
            let yaml = render_cli_config_yaml(&cfg);
            writer.write_workspace_cli_config(CLI_CONFIG_REL_PATH, yaml.as_bytes())?;
        }
        if args.json {
            emit_default_profile_json("clear_default_profile", serde_json::Value::Null, None)?;
        } else {
            println!("Cleared default model profile from {CLI_CONFIG_REL_PATH}.");
        }
        return Ok(());
    }

    let pid = args
        .profile_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| CliFailure::usage("profile ID must not be empty"))?;
    let found_in_ws = match ro.db_state() {
        CliDbState::Ready { .. } | CliDbState::InMemory => ro
            .workspace_read_services()
            .get_model_profile(pid)
            .map_err(|err| CliFailure::from_application_error(&err))?
            .is_some(),
        CliDbState::NotInitialized => false,
        CliDbState::MigrationRequired { current, expected } => {
            return Err(CliFailure::runtime(format!(
                "database schema v{current} requires migration to v{expected}"
            )));
        }
        CliDbState::FutureMigration { current, expected } => {
            return Err(CliFailure::runtime(format!(
                "database schema v{current} is newer than supported v{expected}"
            )));
        }
    };
    let found_global = if found_in_ws {
        false
    } else {
        find_global_profile(pid)?.is_some()
    };
    if !found_in_ws && !found_global {
        let msg = if matches!(ro.db_state(), CliDbState::NotInitialized) {
            format!(
                "model profile '{pid}' not found (not in global profiles and workspace database not initialized)"
            )
        } else {
            format!("model profile '{pid}' not found")
        };
        return Err(CliFailure::runtime(msg)
            .with_error_code("MODEL_NOT_FOUND")
            .with_next_command("prompt2aws models list"));
    }

    cfg.default_profile = Some(pid.to_string());
    let yaml = render_cli_config_yaml(&cfg);
    let writer = composition_builders::build_output_writer(global)?;
    let written = writer.write_workspace_cli_config(CLI_CONFIG_REL_PATH, yaml.as_bytes())?;
    if args.json {
        emit_default_profile_json(
            "set_default_profile",
            serde_json::json!(pid),
            Some(&written),
        )?;
    } else {
        println!(
            "Set default model profile to '{pid}' in '{}'.",
            written.display()
        );
    }
    Ok(())
}
