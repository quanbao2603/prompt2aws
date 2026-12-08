//! Catalog, IaC starter/validation, review, drift, pricing, simulation, chat & model IPC.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};

use base64::Engine as _;
use p2a_application::{
    parse_guardrail_policy, ApplicationError, DriftComparePathRequest, DriftSyncApplyRequest,
    DriftSyncDirection, IacTargetFormat, SaveModelProfileRequest,
};
use p2a_ports::{
    ApprovalActor, ApprovalToken, NeverCancelled, PortErrorCategory, RuntimeRunRecord,
    SessionModelProfile,
};
use p2a_schema::fingerprint_topology;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::{
    next_random_nonce, unix_now, unix_now_millis, DesktopIpcBridge, DesktopIpcResponse,
    API_CONTRACT_VERSION,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DesktopDriftSyncApplyRequest {
    pub direction: DriftSyncDirection,
    pub proposal_id: String,
    pub expected_document_revision: u64,
    pub base_topology_fingerprint: String,
    pub approval_token: ApprovalToken,
    #[serde(default)]
    pub request_id: Option<String>,
    #[serde(default)]
    pub target_rel_path: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DesktopSaveSessionModelRequest {
    #[serde(default)]
    pub id: Option<String>,
    pub provider_preset: String,
    pub protocol: String,
    pub model_id: String,
    #[serde(default)]
    pub api_key: Option<String>,
    #[serde(default)]
    pub clear_api_key: Option<bool>,
    #[serde(default)]
    pub base_url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct DesktopSessionModelDto {
    pub id: String,
    pub provider_preset: String,
    pub protocol: String,
    pub model_id: String,
    pub base_url: Option<String>,
    pub has_api_key: bool,
    pub storage_mode: String,
}

impl From<SessionModelProfile> for DesktopSessionModelDto {
    fn from(p: SessionModelProfile) -> Self {
        Self {
            id: p.id,
            provider_preset: p.provider_preset,
            protocol: p.protocol,
            model_id: p.model_id,
            base_url: p.base_url,
            has_api_key: p.has_api_key,
            storage_mode: p.storage_mode.as_str().to_string(),
        }
    }
}

impl DesktopIpcBridge {
    pub fn cmd_search_catalog(&self, query: &str, limit: Option<usize>) -> DesktopIpcResponse {
        let clamped = limit.unwrap_or(28).clamp(1, 1000);
        let catalog = self.services.catalog.snapshot();
        let hits = self.services.catalog.search_or_browse(query, clamped);
        DesktopIpcResponse::ok(json!({
            "api_version": API_CONTRACT_VERSION,
            "asset_mode": catalog.asset_mode().as_str(),
            "total_icons": catalog.catalog().icons.len(),
            "release_date": catalog.catalog().source.release_date,
            "content_hash": catalog.catalog().content_hash,
            "results": hits
        }))
    }

    pub fn cmd_get_catalog_metadata(&self) -> DesktopIpcResponse {
        let meta = self.services.catalog.metadata();
        DesktopIpcResponse::ok(json!({
            "api_version": API_CONTRACT_VERSION,
            "container_allowed_parents": meta.container_allowed_parents,
            "services": meta.services,
            "quick_connect_slugs": meta.quick_connect_slugs,
            "builtin_containers": meta.builtin_containers
        }))
    }

    pub fn cmd_get_catalog_icon(&self, asset_path: &str) -> DesktopIpcResponse {
        match self.services.catalog.resolve_icon_svg(asset_path) {
            Ok(Some(bytes)) => match String::from_utf8(bytes) {
                Ok(svg) => DesktopIpcResponse::ok(json!({
                    "api_version": API_CONTRACT_VERSION, "asset_path": asset_path,
                    "mime_type": "image/svg+xml", "svg": svg
                })),
                Err(err) => DesktopIpcResponse::ok(json!({
                    "api_version": API_CONTRACT_VERSION, "asset_path": asset_path,
                    "mime_type": "image/svg+xml", "encoding": "base64",
                    "data": base64::engine::general_purpose::STANDARD.encode(err.into_bytes())
                })),
            },
            Ok(None) => DesktopIpcResponse::err(
                "ICON_NOT_FOUND",
                "icon asset not found in local catalog cache",
            ),
            Err(ApplicationError::Port(pe)) if pe.category == PortErrorCategory::PolicyDenied => {
                DesktopIpcResponse::err("SECURITY_PATH_TRAVERSAL", "invalid icon asset path")
            }
            Err(err) => DesktopIpcResponse::from_app(err),
        }
    }

    pub fn cmd_sync_catalog(&self) -> DesktopIpcResponse {
        DesktopIpcResponse::from_res((|| {
            let sync = self.services.catalog.sync_official_icons(&NeverCancelled)?;
            Ok(json!({ "api_version": API_CONTRACT_VERSION, "sync": sync }))
        })())
    }

    pub fn cmd_generate_terraform(&self, document_id: &str) -> DesktopIpcResponse {
        self.cmd_generate_iac(document_id, None, None)
    }

    pub fn cmd_generate_iac(
        &self,
        document_id: &str,
        format: Option<&str>,
        page_id: Option<&str>,
    ) -> DesktopIpcResponse {
        DesktopIpcResponse::from_res((|| {
            let iac_format = parse_iac_target_format(format)?;
            let doc = self.open_doc(document_id)?;
            let clean_page = page_id.map(str::trim).filter(|s| !s.is_empty());
            let bundle = self.services.iac.generate_iac_bundle(
                &doc,
                clean_page,
                iac_format,
                Default::default(),
            )?;
            Ok(json!({ "api_version": API_CONTRACT_VERSION, "bundle": bundle }))
        })())
    }

    pub fn cmd_review_document(
        &self,
        document_id: &str,
        budget: Option<f64>,
        strict: bool,
        include_not_applicable: bool,
    ) -> DesktopIpcResponse {
        DesktopIpcResponse::from_res((|| {
            let doc = self.open_doc(document_id)?;
            let now = unix_now();
            let bundle = self.services.governance.review_document(
                &doc,
                budget,
                Vec::new(),
                now,
                strict,
                include_not_applicable,
            )?;
            static DESKTOP_WAF_RUN_SEQ: AtomicU64 = AtomicU64::new(1);
            let seq = DESKTOP_WAF_RUN_SEQ.fetch_add(1, Ordering::Relaxed);
            let nonce_suffix: String = next_random_nonce()
                .unwrap_or_else(|_| format!("{seq:08x}"))
                .chars()
                .take(8)
                .collect();
            self.services.runtime_runs.save_run(&RuntimeRunRecord {
                run_id: format!("waf_{}_{}_{}_{}", doc.meta.id, now, seq, nonce_suffix),
                document_id: doc.meta.id.clone(),
                kind: "architecture_findings".to_string(),
                status: if bundle.review.guardrail_passed {
                    "completed"
                } else {
                    "blocked"
                }
                .to_string(),
                engine_version: bundle.review.engine_version.clone(),
                document_revision: doc.document_revision,
                fingerprint: fingerprint_topology(&doc).unwrap_or_default(),
                artifact: json!({
                    "ruleset_version": bundle.review.ruleset_version,
                    "ruleset_hash": bundle.review.ruleset_hash,
                    "summary": bundle.review.summary,
                    "guardrail_passed": bundle.review.guardrail_passed,
                }),
                created_at_epoch_secs: now,
                expires_at_epoch_secs: None,
            })?;
            Ok(json!({
                "api_version": API_CONTRACT_VERSION, "document_id": doc.meta.id,
                "document_revision": doc.document_revision, "bundle": bundle
            }))
        })())
    }

    pub fn cmd_validate_iac(
        &self,
        document_id: &str,
        files: Option<BTreeMap<String, String>>,
        page_id: Option<&str>,
    ) -> DesktopIpcResponse {
        DesktopIpcResponse::from_res((|| {
            let files = match files {
                Some(f) => f,
                None => {
                    let doc = self.open_doc(document_id)?;
                    self.services
                        .iac
                        .generate_terraform_bundle(&doc, page_id, Default::default())?
                        .files
                }
            };
            let report = self.services.iac.validate_hcl_offline(&files);
            Ok(json!({
                "api_version": API_CONTRACT_VERSION, "document_id": document_id,
                "files_validated": files.len(), "report": report
            }))
        })())
    }

    pub fn cmd_compare_drift(
        &self,
        document_id: &str,
        source_kind: &str,
        source_id: Option<&str>,
        content: &str,
        policy: Option<&str>,
    ) -> DesktopIpcResponse {
        DesktopIpcResponse::from_res((|| {
            let doc = self.open_doc(document_id)?;
            let src_id = source_id
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("uploaded-iac");
            let observed = format!("epoch:{}", unix_now());
            let comparison = self.services.governance.compare_diagram_against_iac(
                &doc,
                source_kind,
                src_id,
                content,
                parse_guardrail_policy(policy),
                &observed,
            )?;
            Ok(json!({
                "api_version": API_CONTRACT_VERSION, "document_id": doc.meta.id,
                "document_revision": doc.document_revision, "requires_approval": true,
                "comparison": comparison
            }))
        })())
    }

    pub fn cmd_list_workspace_iac_files(&self) -> DesktopIpcResponse {
        DesktopIpcResponse::from_res((|| {
            let files = self.services.list_workspace_iac_files()?;
            Ok(json!({ "api_version": API_CONTRACT_VERSION, "files": files }))
        })())
    }

    pub fn cmd_compare_drift_path(
        &self,
        document_id: &str,
        rel_path: &str,
        source_kind: Option<&str>,
        policy: Option<&str>,
    ) -> DesktopIpcResponse {
        DesktopIpcResponse::from_res((|| {
            let nonce = next_random_nonce()?;
            let outcome =
                self.services
                    .compare_drift_from_workspace_path(&DriftComparePathRequest {
                        document_id: document_id.to_string(),
                        rel_path: rel_path.to_string(),
                        source_kind: source_kind.map(str::to_string),
                        policy: policy.map(str::to_string),
                        actor: ApprovalActor::WebUser,
                        nonce,
                        now_epoch_secs: unix_now(),
                    })?;
            Ok(json!({
                "api_version": API_CONTRACT_VERSION,
                "proposal_id": outcome.proposal_id,
                "document_id": outcome.document_id,
                "document_revision": outcome.document_revision,
                "base_topology_fingerprint": outcome.base_topology_fingerprint,
                "source_rel_path": outcome.source_rel_path,
                "source_kind": outcome.source_kind,
                "source_fingerprint": outcome.source_fingerprint,
                "requires_approval": outcome.requires_approval,
                "approval_token": outcome.approval_token,
                "comparison": outcome.comparison
            }))
        })())
    }

    pub fn cmd_apply_drift_sync(
        &self,
        document_id: &str,
        req: DesktopDriftSyncApplyRequest,
    ) -> DesktopIpcResponse {
        DesktopIpcResponse::from_res((|| {
            let now = unix_now();
            let request_id = req
                .request_id
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| format!("desk-drift-{now}"));
            let outcome = self
                .services
                .apply_drift_sync(&DriftSyncApplyRequest {
                    document_id: document_id.to_string(),
                    direction: req.direction,
                    proposal_id: req.proposal_id,
                    expected_document_revision: req.expected_document_revision,
                    base_topology_fingerprint: req.base_topology_fingerprint,
                    approval_token: req.approval_token,
                    actor: ApprovalActor::WebUser,
                    request_id,
                    target_rel_path: req.target_rel_path,
                    now_epoch_secs: now,
                })
                .map_err(DesktopIpcResponse::from_app_approval)?;
            Ok(json!({ "api_version": API_CONTRACT_VERSION, "outcome": outcome }))
        })())
    }

    pub fn cmd_estimate_pricing(&self, document_id: &str) -> DesktopIpcResponse {
        DesktopIpcResponse::from_res((|| {
            let doc = self.open_doc(document_id)?;
            let pricing = self.services.pricing.estimate_offline(&doc, None)?;
            Ok(json!({ "api_version": API_CONTRACT_VERSION, "pricing": pricing }))
        })())
    }

    pub fn cmd_simulate(&self, document_id: &str, seed: u64) -> DesktopIpcResponse {
        self.cmd_simulate_with_options(document_id, None, Some(seed), None, None)
    }

    pub fn cmd_simulate_with_options(
        &self,
        document_id: &str,
        page_id: Option<&str>,
        seed: Option<u64>,
        initial_requests: Option<u32>,
        max_events: Option<u64>,
    ) -> DesktopIpcResponse {
        DesktopIpcResponse::from_res((|| {
            let doc = self.open_doc(document_id)?;
            let sim_cfg = serde_json::from_value(json!({
                "page_id": page_id,
                "seed": seed.unwrap_or(42),
                "initial_requests": initial_requests.unwrap_or(200).clamp(1, 50_000),
                "max_events": max_events.unwrap_or(50_000).clamp(1, 500_000),
                "mode": "pure"
            }))
            .map_err(|e| DesktopIpcResponse::err("SIM_INVALID_CONFIG", e.to_string()))?;
            let out = self.services.simulation.simulate_architecture(
                &doc,
                &sim_cfg,
                Default::default(),
                &NeverCancelled,
            )?;
            Ok(json!({
                "api_version": API_CONTRACT_VERSION, "provenance": out.provenance,
                "run": out.run, "simulation": out.run
            }))
        })())
    }

    pub fn cmd_workbench_snapshot(&self, document_id: &str, seed: u64) -> DesktopIpcResponse {
        DesktopIpcResponse::from_res((|| {
            let doc = self.open_doc(document_id)?;
            let sim_cfg = serde_json::from_value(json!({
                "page_id": Value::Null, "seed": seed, "initial_requests": 200u32,
                "max_events": 50_000u64, "mode": "pure"
            }))
            .map_err(|e| DesktopIpcResponse::err("SIM_INVALID_CONFIG", e.to_string()))?;
            let tf = self
                .services
                .iac
                .generate_terraform_bundle(&doc, None, Default::default())?;
            let pricing = self.services.pricing.estimate_offline(&doc, None)?;
            let sim = self.services.simulation.simulate_architecture(
                &doc,
                &sim_cfg,
                Default::default(),
                &NeverCancelled,
            )?;
            Ok(json!({
                "terraform_files": tf.files.keys().collect::<Vec<_>>(), "pricing": pricing,
                "simulation": sim.run, "simulation_provenance": sim.provenance
            }))
        })())
    }

    pub fn cmd_list_chat_messages(
        &self,
        document_id: &str,
        limit: Option<usize>,
    ) -> DesktopIpcResponse {
        DesktopIpcResponse::from_res((|| {
            let clamped = limit.unwrap_or(100).clamp(1, 500);
            let messages = self.services.list_chat_messages(document_id, clamped)?;
            Ok(json!({
                "api_version": API_CONTRACT_VERSION, "document_id": document_id, "messages": messages
            }))
        })())
    }

    pub fn cmd_clear_chat_messages(&self, document_id: &str) -> DesktopIpcResponse {
        DesktopIpcResponse::from_res((|| {
            let cleared = self.services.clear_chat_messages(document_id)?;
            Ok(json!({
                "api_version": API_CONTRACT_VERSION, "document_id": document_id, "cleared": cleared
            }))
        })())
    }

    pub fn cmd_list_session_models(&self) -> DesktopIpcResponse {
        let models: Vec<DesktopSessionModelDto> = self
            .services
            .models
            .list_profiles()
            .unwrap_or_default()
            .into_iter()
            .map(Into::into)
            .collect();
        DesktopIpcResponse::ok(json!({ "api_version": API_CONTRACT_VERSION, "models": models }))
    }

    pub fn cmd_save_session_model(
        &self,
        req: DesktopSaveSessionModelRequest,
    ) -> DesktopIpcResponse {
        DesktopIpcResponse::from_res((|| {
            let (model, models) = self.services.models.save_profile(
                SaveModelProfileRequest {
                    id: req.id,
                    provider_preset: req.provider_preset,
                    protocol: req.protocol,
                    model_id: req.model_id,
                    api_key: req.api_key,
                    clear_api_key: req.clear_api_key.unwrap_or(false),
                    base_url: req.base_url,
                },
                unix_now_millis(),
            )?;
            let model_dto: DesktopSessionModelDto = model.into();
            let models_dto: Vec<DesktopSessionModelDto> =
                models.into_iter().map(Into::into).collect();
            Ok(
                json!({ "api_version": API_CONTRACT_VERSION, "model": model_dto, "models": models_dto }),
            )
        })())
    }

    pub fn cmd_delete_session_model(&self, id: &str) -> DesktopIpcResponse {
        DesktopIpcResponse::from_res((|| {
            let remaining = self.services.models.delete_profile(id)?;
            let models: Vec<DesktopSessionModelDto> =
                remaining.into_iter().map(Into::into).collect();
            Ok(json!({ "api_version": API_CONTRACT_VERSION, "deleted_id": id, "models": models }))
        })())
    }

    pub fn cmd_get_byok_status(&self) -> DesktopIpcResponse {
        let status = self.services.models.byok_status();
        DesktopIpcResponse::ok(byok_status_json(&status, None))
    }

    pub fn cmd_set_byok_session(
        &self,
        provider: &str,
        api_key: Option<&str>,
        base_url: Option<Option<&str>>,
    ) -> DesktopIpcResponse {
        DesktopIpcResponse::from_res((|| {
            let status = self
                .services
                .models
                .upsert_byok_key(provider, api_key, base_url)?;
            Ok(byok_status_json(&status, None))
        })())
    }

    pub fn cmd_delete_byok_session(&self, provider: &str) -> DesktopIpcResponse {
        let deleted_provider = provider.trim().to_ascii_lowercase();
        DesktopIpcResponse::from_res((|| {
            let status = self.services.models.delete_byok_key(provider)?;
            Ok(byok_status_json(&status, Some(&deleted_provider)))
        })())
    }
}

fn byok_status_json(status: &p2a_application::ByokStatus, deleted_provider: Option<&str>) -> Value {
    let mut val = json!({
        "api_version": API_CONTRACT_VERSION,
        "providers": status.providers,
        "openai_compatible_base_url": status.openai_compatible_base_url,
        "storage_mode": status.storage_mode,
        "session_storage_mode": status.session_storage_mode,
        "sources": status.sources
    });
    if let Some(dp) = deleted_provider {
        val["deleted_provider"] = json!(dp);
    }
    val
}

fn parse_iac_target_format(raw: Option<&str>) -> Result<IacTargetFormat, DesktopIpcResponse> {
    match raw
        .unwrap_or("terraform")
        .trim()
        .to_ascii_lowercase()
        .as_str()
    {
        "" | "terraform" | "tf" => Ok(IacTargetFormat::Terraform),
        "cloudformation" | "cfn" | "cfn_yaml" => Ok(IacTargetFormat::CloudFormation),
        "cdk" | "cdk_typescript" | "cdk_ts" => Ok(IacTargetFormat::CdkTypeScript),
        other => Err(DesktopIpcResponse::err(
            "IAC_UNSUPPORTED_FORMAT",
            format!("unsupported IaC format '{other}' (expected terraform|cloudformation|cdk)"),
        )),
    }
}
