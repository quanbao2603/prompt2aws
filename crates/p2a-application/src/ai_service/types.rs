//! DTOs, provenance models, and ID hashing helpers for `AiArchitectureService`.

use std::collections::BTreeMap;

use p2a_ai::{
    ArchitectureBlueprint, DistillMode, HealRoundTrace, LongSpecMode, LongSpecProvenance,
    NormalizationReport, SemanticHealConfig, SemanticHealStatus, SpecCoverageReport,
    TopologyDiffSummary,
};
use p2a_layout::{LayoutOptions, LayoutResult};
use p2a_ports::{
    AiProviderCapabilities, ApprovalActor, ApprovalDecision, ApprovalToken, TokenUsage,
};
use p2a_schema::layout::LayoutOverrides;
use p2a_schema::patch::PatchConflict;
use p2a_schema::profiles::DocumentProfiles;
use p2a_schema::{
    canonicalize_document, AiSelection, ArchitectureDocument, ArchitecturePage, DocumentMeta,
    FlowDirection, Topology, TopologyPatch, ValidationReport, CURRENT_SCHEMA_VERSION,
    CURRENT_SPEC_REVISION,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// Constructs and canonicalizes a clean revision-0 starter document for AI generation/proposals.
pub fn build_starter_document(
    document_id: &str,
    document_title: &str,
    page_id: &str,
    page_name: &str,
) -> ArchitectureDocument {
    let starter = ArchitectureDocument {
        schema_version: CURRENT_SCHEMA_VERSION,
        spec_revision: CURRENT_SPEC_REVISION.to_string(),
        document_revision: 0,
        meta: DocumentMeta {
            id: document_id.to_string(),
            title: document_title.to_string(),
            description: Some("Generated via prompt2aws semantic AI engine".to_string()),
            default_region: Some("us-east-1".to_string()),
            aws_account_alias: None,
            catalog_ref: None,
            tags: vec!["ai-generated".to_string()],
        },
        pages: vec![ArchitecturePage {
            id: page_id.to_string(),
            name: page_name.to_string(),
            direction: FlowDirection::Lr,
            profiles: vec!["aws".to_string()],
            topology: Topology::default(),
            layout_overrides: LayoutOverrides::default(),
            projections: Default::default(),
        }],
        profiles: DocumentProfiles::default(),
        extensions: BTreeMap::new(),
    };
    canonicalize_document(&starter)
}

/// Runtime-run `kind` for persisted multi-page long-spec previews (`B7-C07`).
pub const LONG_SPEC_PREVIEW_RUN_KIND: &str = "long_spec_preview";
/// Maximum redacted prompt excerpt persisted into SQLite `ai_chat_messages` (`B7-C07`).
pub const MAX_BOUNDED_CHAT_EXCERPT_BYTES: usize = 2_048;

/// Bounded chat summary replacing huge raw PRD text in `ai_chat_messages` (`B7-C07`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BoundedChatSummary {
    pub prompt_source_digest: String,
    pub summary_excerpt_redacted: String,
    pub was_truncated: bool,
}

/// Computes SHA-256 `prompt_source_digest` and bounds long prompts (> 2K chars or > 8 KiB) to
/// a redacted excerpt `<= 2_048` bytes so SQLite chat history never stores 200K raw PRDs (`B7-C07`).
pub fn summarize_prompt_for_chat(prompt: &str) -> BoundedChatSummary {
    let digest = format!("sha256:{}", hex::encode(Sha256::digest(prompt.as_bytes())));
    let (redacted, _) = p2a_security_core::Redactor::new().redact_text(prompt.trim());
    let is_long = prompt.chars().count() > 2_000 || prompt.len() > 8 * 1024;
    if !is_long && redacted.len() <= MAX_BOUNDED_CHAT_EXCERPT_BYTES {
        return BoundedChatSummary {
            prompt_source_digest: digest,
            summary_excerpt_redacted: redacted,
            was_truncated: false,
        };
    }
    let prefix = format!("[long-spec {digest}] ");
    let budget = MAX_BOUNDED_CHAT_EXCERPT_BYTES.saturating_sub(prefix.len() + 3);
    let mut cut = budget.min(redacted.len());
    while cut > 0 && !redacted.is_char_boundary(cut) {
        cut -= 1;
    }
    BoundedChatSummary {
        prompt_source_digest: digest,
        summary_excerpt_redacted: format!("{prefix}{}...", &redacted[..cut]),
        was_truncated: true,
    }
}

/// Maximum accepted byte length for an `Ask` question before AI egress (`WL-4`).
pub const MAX_ASK_PROMPT_BYTES: usize = 32 * 1024;
/// Maximum serialized topology context byte budget for `Ask` requests (`WL-4`).
pub const MAX_ASK_CONTEXT_BYTES: usize = 128 * 1024;

/// Request DTO for read-only `AskArchitectureQuestion` (`WL-4`).
#[derive(Debug, Clone)]
pub struct AskArchitectureRequest {
    pub document_id: String,
    pub page_id: Option<String>,
    pub question: String,
    pub selected_nodes: Vec<String>,
    pub selected_containers: Vec<String>,
    pub request_id: String,
    pub actor: ApprovalActor,
    pub model_profile_id: Option<String>,
    pub provider: Option<String>,
    pub model: Option<String>,
    pub max_output_tokens: u32,
    pub max_context_bytes: usize,
}

/// Read-only Markdown answer returned by `AskArchitectureQuestion` (zero `TopologyPatch`, zero mutation).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AskArchitectureResponse {
    pub request_id: String,
    pub provider_id: String,
    pub model_id: String,
    pub answer_markdown: String,
    pub prompt_redactions: usize,
    pub usage: TokenUsage,
}

/// Request DTO for read-only `DistillSpec` (`Wave U8 / P1-5`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DistillSpecRequest {
    pub prompt: String,
    pub request_id: String,
    pub actor: ApprovalActor,
    pub model_profile_id: Option<String>,
    pub provider: Option<String>,
    pub model: Option<String>,
    pub max_output_tokens: u32,
}

/// Read-only distilled Architecture Brief response (`Wave U8 / P1-5`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DistillSpecResponse {
    pub request_id: String,
    pub provider_id: String,
    pub model_id: String,
    pub brief_markdown: String,
    pub input_chars: usize,
    pub output_chars: usize,
    pub detected_services: Vec<String>,
    pub prompt_redactions: usize,
    pub mode: DistillMode,
}

/// Provenance bound to every AI proposal (`AGENTS.md` §16.0 & phase-4 §0.1).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProposalProvenance {
    pub proposal_id: String,
    pub document_id: String,
    pub page_id: String,
    pub base_document_revision: u64,
    pub base_topology_fingerprint: String,
    pub base_full_fingerprint: String,
    pub provider_id: String,
    pub model_id: String,
    pub request_id: String,
    pub capabilities: AiProviderCapabilities,
    pub created_at_epoch_secs: u64,
    pub expires_at_epoch_secs: u64,
    pub nonce: String,
    pub prompt_redactions: usize,
}

/// Preview outcome returned by `GenerateTopology` and `PatchTopology`.
/// NEVER mutates or commits the source document directly (`AGENTS.md` §7).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AiProposalPreview {
    pub status: SemanticHealStatus,
    pub provenance: ProposalProvenance,
    pub rounds_used: u8,
    pub traces: Vec<HealRoundTrace>,
    pub proposed_document: Option<ArchitectureDocument>,
    pub pass1_document: Option<ArchitectureDocument>,
    pub patch: Option<TopologyPatch>,
    pub diff: Option<TopologyDiffSummary>,
    pub conflicts: Vec<PatchConflict>,
    pub validation: ValidationReport,
    pub layout_preview: Option<LayoutResult>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub page_layouts: Vec<LayoutResult>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blueprint: Option<ArchitectureBlueprint>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub coverage_report: Option<SpecCoverageReport>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub long_spec_provenance: Option<LongSpecProvenance>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub normalization_report: Option<NormalizationReport>,
    pub approval_decision: ApprovalDecision,
    pub requires_approval: bool,
    pub last_raw_response_redacted: Option<String>,
}

/// Request DTO for `GenerateTopology` (creating a new architecture from a prompt).
#[derive(Debug, Clone)]
pub struct GenerateTopologyRequest {
    pub document_id: String,
    pub document_title: String,
    pub page_id: String,
    pub page_name: String,
    pub user_prompt: String,
    pub request_id: String,
    pub actor: ApprovalActor,
    pub now_epoch_secs: u64,
    pub ttl_secs: u64,
    pub heal_config: SemanticHealConfig,
    pub layout_options: LayoutOptions,
    pub spec_mode: LongSpecMode,
    pub max_pages: Option<u8>,
    pub max_requirements: Option<u8>,
    pub deadline_ms: Option<u64>,
    pub prompt_source_digest: Option<String>,
}

impl Default for GenerateTopologyRequest {
    fn default() -> Self {
        Self {
            document_id: "generated-architecture".to_string(),
            document_title: "Generated AWS Architecture".to_string(),
            page_id: "page_main".to_string(),
            page_name: "Main Architecture".to_string(),
            user_prompt: String::new(),
            request_id: String::new(),
            actor: ApprovalActor::WebUser,
            now_epoch_secs: 0,
            ttl_secs: 900,
            heal_config: SemanticHealConfig::default(),
            layout_options: LayoutOptions::default(),
            spec_mode: LongSpecMode::Auto,
            max_pages: None,
            max_requirements: None,
            deadline_ms: None,
            prompt_source_digest: None,
        }
    }
}

/// Bounded semantic conversation turn passed into AI patch prompt context.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatHistoryTurn {
    pub role: String,
    pub content: String,
}

/// Redacted chat turn input passed to [`crate::facades::AiArchitectFacade::append_chat_turns`].
#[derive(Debug, Clone)]
pub struct NewChatTurn {
    pub role: String,
    pub content: String,
    pub created_at: u64,
}

/// Redacts secrets from chat message text using the pure core `Redactor`.
pub fn redact_chat_text(input: &str) -> String {
    p2a_security_core::Redactor::new().redact_text(input).0
}

/// Request DTO for `PatchTopology` (surgically editing an existing architecture).
#[derive(Debug, Clone)]
pub struct PatchTopologyRequest {
    pub page_id: String,
    pub user_prompt: String,
    pub selection: AiSelection,
    pub request_id: String,
    pub actor: ApprovalActor,
    pub now_epoch_secs: u64,
    pub ttl_secs: u64,
    pub heal_config: SemanticHealConfig,
    pub layout_options: LayoutOptions,
    pub history_context: Vec<ChatHistoryTurn>,
}

/// Commit request enforcing Edit Gate + approval token verification (`AGENTS.md` §5.4 & §16.0).
#[derive(Debug, Clone)]
pub struct CommitProposalRequest {
    pub expected_document_revision: u64,
    pub expected_topology_fingerprint: String,
    pub actor: ApprovalActor,
    pub approval_token: Option<ApprovalToken>,
    pub now_epoch_secs: u64,
}

/// Committed result + structured audit entry (zero secrets).
#[derive(Debug, Clone)]
pub struct CommitProposalResult {
    pub document: ArchitectureDocument,
    pub audit_event: ProposalAuditEvent,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProposalAuditEvent {
    pub proposal_id: String,
    pub action: String,
    pub actor: String,
    pub document_id: String,
    pub from_revision: u64,
    pub to_revision: u64,
    pub topology_fingerprint: String,
    pub provider_id: String,
    pub model_id: String,
    pub token_nonce: String,
}

/// Cohesive internal input for constructing `ProposalProvenance`.
pub(super) struct ProvenanceBuildInput<'a> {
    pub doc: &'a ArchitectureDocument,
    pub page_id: &'a str,
    pub base_topo_fp: &'a str,
    pub base_full_fp: &'a str,
    pub provider_id: &'a str,
    pub model_id: &'a str,
    pub request_id: &'a str,
    pub capabilities: AiProviderCapabilities,
    pub created_at_epoch_secs: u64,
    pub expires_at_epoch_secs: u64,
    pub prompt_redactions: usize,
}

pub(super) fn build_provenance(input: ProvenanceBuildInput<'_>) -> ProposalProvenance {
    let rev_str = input.doc.document_revision.to_string();
    let created_str = input.created_at_epoch_secs.to_string();
    let proposal_id = hash_id(&[
        "prop",
        &input.doc.meta.id,
        input.page_id,
        &rev_str,
        input.base_topo_fp,
        input.request_id,
    ]);
    let nonce = hash_id(&[
        "nonce",
        &proposal_id,
        &created_str,
        input.provider_id,
        input.model_id,
    ]);
    ProposalProvenance {
        proposal_id,
        document_id: input.doc.meta.id.clone(),
        page_id: input.page_id.to_string(),
        base_document_revision: input.doc.document_revision,
        base_topology_fingerprint: input.base_topo_fp.to_string(),
        base_full_fingerprint: input.base_full_fp.to_string(),
        provider_id: input.provider_id.to_string(),
        model_id: input.model_id.to_string(),
        request_id: input.request_id.to_string(),
        capabilities: input.capabilities,
        created_at_epoch_secs: input.created_at_epoch_secs,
        expires_at_epoch_secs: input.expires_at_epoch_secs,
        nonce,
        prompt_redactions: input.prompt_redactions,
    }
}

pub(super) fn hash_id(parts: &[&str]) -> String {
    let mut h = Sha256::new();
    for p in parts {
        h.update(p.as_bytes());
        h.update(b"|");
    }
    let digest = hex::encode(h.finalize());
    let short: String = digest.chars().take(16).collect();
    format!("{}_{short}", parts.first().copied().unwrap_or("id"))
}
