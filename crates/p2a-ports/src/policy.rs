//! Approval policy port and semantically-bound approval tokens (`AGENTS.md` §8 & §16.0).

use serde::{Deserialize, Serialize};

/// Strongly typed proposal identifier (`Refactor R5`).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct ProposalId(pub String);

impl ProposalId {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Separation between technical diagnostics, business workflow audit, and security events (`Refactor R5`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuditCategory {
    Technical,
    Business,
    Security,
}

/// Actor requesting an action (distinguishes `cli`, `web`, `canvas`, `ai`, `mcp-agent:<client>` per `AGENTS.md` §10 & Refactor R5).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ApprovalActor {
    CliUser,
    WebUser,
    CanvasUser,
    AiAssistant,
    McpAgent { client: String },
    System,
}

impl ApprovalActor {
    pub fn audit_label(&self) -> String {
        match self {
            Self::CliUser => "cli-user".to_string(),
            Self::WebUser => "web-user".to_string(),
            Self::CanvasUser => "canvas-user".to_string(),
            Self::AiAssistant => "ai-assistant".to_string(),
            Self::McpAgent { client } => format!("mcp-agent:{client}"),
            Self::System => "system".to_string(),
        }
    }
}

/// Structured approval request tying an actor, action, document revision, and fingerprint (`Refactor R5`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApprovalRequest {
    pub proposal_id: ProposalId,
    pub actor: ApprovalActor,
    pub action: ProposedAction,
    pub document_id: String,
    pub expected_revision: u64,
    pub topology_fingerprint: String,
    /// CLI `--yes` flag is only explicit human intent, never a bypass of Edit Gate/token/audit.
    pub explicit_cli_yes: bool,
}

/// Structured action evaluated by `PolicyPort` before execution or commit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum ProposedAction {
    CommitAiProposal {
        has_destructive_deletes: bool,
        affected_elements: usize,
        summary: String,
    },
    DeleteContainerWithChildren {
        container_id: String,
        descendant_count: usize,
    },
    DeleteNodeWithEdges {
        node_id: String,
        edge_count: usize,
    },
    ImportOverwrite {
        target_id: String,
    },
    OverwriteFile {
        path_display: String,
    },
    SyncCatalog {
        source: String,
    },
    RestoreVersion {
        document_id: String,
        target_version: u64,
    },
    CloudDeploy {
        target: String,
    },
    CloudDestroy {
        target: String,
    },
    ExternalWrite {
        target: String,
    },
}

impl ProposedAction {
    pub fn action_name(&self) -> &'static str {
        match self {
            Self::CommitAiProposal { .. } => "commit_ai_proposal",
            Self::DeleteContainerWithChildren { .. } => "delete_container_with_children",
            Self::DeleteNodeWithEdges { .. } => "delete_node_with_edges",
            Self::ImportOverwrite { .. } => "import_overwrite",
            Self::OverwriteFile { .. } => "overwrite_file",
            Self::SyncCatalog { .. } => "sync_catalog",
            Self::RestoreVersion { .. } => "restore_version",
            Self::CloudDeploy { .. } => "cloud_deploy",
            Self::CloudDestroy { .. } => "cloud_destroy",
            Self::ExternalWrite { .. } => "external_write",
        }
    }
}

/// Decision returned by `PolicyPort`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum ApprovalDecision {
    Allowed,
    RequiresApproval { reason: String, summary: String },
    Denied { reason: String },
}

impl ApprovalDecision {
    pub fn requires_approval(&self) -> bool {
        matches!(self, Self::RequiresApproval { .. })
    }

    pub fn is_denied(&self) -> bool {
        matches!(self, Self::Denied { .. })
    }
}

/// Semantically-bound one-time approval token (`AGENTS.md` §16.0).
///
/// Binds `proposal_id`, `action`, `actor`, `document_id`, `expected_revision`,
/// `topology_fingerprint`, `expires_at_epoch_secs`, and a unique `nonce` so tokens
/// cannot be replayed or applied to a mutated document.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApprovalToken {
    pub token_id: String,
    pub proposal_id: String,
    pub action: String,
    pub actor: ApprovalActor,
    pub document_id: String,
    pub expected_revision: u64,
    pub topology_fingerprint: String,
    pub expires_at_epoch_secs: u64,
    pub nonce: String,
    /// Optional keyed HMAC-SHA256 tag generated and verified by `p2a-security::ApprovalTokenGuard`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signature: Option<String>,
}

impl ApprovalToken {
    /// Deterministic canonical signing string over all security-bound fields of this token.
    pub fn canonical_signing_payload(&self) -> String {
        format!(
            "v1|{}|{}|{}|{}|{}|{}|{}|{}|{}",
            self.token_id,
            self.proposal_id,
            self.action,
            self.actor.audit_label(),
            self.document_id,
            self.expected_revision,
            self.topology_fingerprint,
            self.expires_at_epoch_secs,
            self.nonce
        )
    }
    /// Verifies that this token matches the exact proposal, document revision,
    /// topology fingerprint, action, actor, and has not expired.
    #[allow(clippy::too_many_arguments)]
    pub fn verify_binding(
        &self,
        proposal_id: &str,
        action: &str,
        actor: &ApprovalActor,
        document_id: &str,
        expected_revision: u64,
        topology_fingerprint: &str,
        now_epoch_secs: u64,
    ) -> Result<(), String> {
        if self.proposal_id != proposal_id {
            return Err(format!(
                "approval token proposal_id mismatch (expected '{proposal_id}')"
            ));
        }
        if self.action != action {
            return Err(format!(
                "approval token action mismatch (expected '{action}')"
            ));
        }
        if &self.actor != actor {
            return Err("approval token actor mismatch".to_string());
        }
        if self.document_id != document_id {
            return Err("approval token document_id mismatch".to_string());
        }
        if self.expected_revision != expected_revision {
            return Err(format!(
                "approval token expected_revision mismatch (expected {expected_revision}, got {})",
                self.expected_revision
            ));
        }
        if self.topology_fingerprint != topology_fingerprint {
            return Err("approval token topology_fingerprint mismatch".to_string());
        }
        if self.nonce.trim().is_empty() {
            return Err("approval token nonce must not be empty".to_string());
        }
        if now_epoch_secs > self.expires_at_epoch_secs {
            return Err("approval token has expired".to_string());
        }
        Ok(())
    }
}

/// Port evaluating whether an action may proceed or requires explicit human approval.
pub trait PolicyPort: Send + Sync {
    fn evaluate_approval(&self, actor: &ApprovalActor, action: &ProposedAction)
        -> ApprovalDecision;
}

/// Standard `prompt2aws` safety policy implementing `AGENTS.md` §8 & §10.
#[derive(Debug, Clone, Copy, Default)]
pub struct DefaultApprovalPolicy;

impl PolicyPort for DefaultApprovalPolicy {
    fn evaluate_approval(
        &self,
        actor: &ApprovalActor,
        action: &ProposedAction,
    ) -> ApprovalDecision {
        match action {
            ProposedAction::CommitAiProposal {
                has_destructive_deletes,
                affected_elements,
                summary,
            } => {
                if *has_destructive_deletes {
                    ApprovalDecision::RequiresApproval {
                        reason: "AI proposal deletes containers with children or nodes with connected edges".to_string(),
                        summary: format!("{summary} ({affected_elements} element(s) affected)"),
                    }
                } else {
                    ApprovalDecision::RequiresApproval {
                        reason: "AI-generated topology changes always require preview and explicit approval before commit".to_string(),
                        summary: format!("{summary} ({affected_elements} element(s) affected)"),
                    }
                }
            }
            ProposedAction::DeleteContainerWithChildren {
                container_id,
                descendant_count,
            } => ApprovalDecision::RequiresApproval {
                reason: format!(
                    "deleting container '{container_id}' affects {descendant_count} nested element(s)"
                ),
                summary: format!("delete container '{container_id}' with {descendant_count} children"),
            },
            ProposedAction::DeleteNodeWithEdges {
                node_id,
                edge_count,
            } => ApprovalDecision::RequiresApproval {
                reason: format!(
                    "deleting node '{node_id}' breaks {edge_count} connected edge(s)"
                ),
                summary: format!("delete node '{node_id}' with {edge_count} edges"),
            },
            ProposedAction::ImportOverwrite { target_id } => ApprovalDecision::RequiresApproval {
                reason: "importing over an existing topology requires explicit approval".to_string(),
                summary: format!("overwrite topology '{target_id}'"),
            },
            ProposedAction::OverwriteFile { path_display } => ApprovalDecision::RequiresApproval {
                reason: "overwriting an existing file requires explicit approval".to_string(),
                summary: format!("overwrite '{path_display}'"),
            },
            ProposedAction::SyncCatalog { source } => ApprovalDecision::RequiresApproval {
                reason: "network catalog sync requires approval".to_string(),
                summary: format!("sync catalog from '{source}'"),
            },
            ProposedAction::RestoreVersion {
                document_id,
                target_version,
            } => ApprovalDecision::RequiresApproval {
                reason: "restoring a historical snapshot replaces current topology".to_string(),
                summary: format!("restore '{document_id}' to version {target_version}"),
            },
            ProposedAction::CloudDeploy { target } => match actor {
                ApprovalActor::McpAgent { .. } => ApprovalDecision::Denied {
                    reason: "MCP agents cannot execute cloud deploy directly".to_string(),
                },
                _ => ApprovalDecision::RequiresApproval {
                    reason: "cloud deploy requires explicit plan and approval".to_string(),
                    summary: format!("deploy '{target}'"),
                },
            },
            ProposedAction::CloudDestroy { target } => match actor {
                ApprovalActor::McpAgent { .. } => ApprovalDecision::Denied {
                    reason: "MCP agents cannot execute cloud destroy directly".to_string(),
                },
                _ => ApprovalDecision::RequiresApproval {
                    reason: "cloud destroy is destructive and requires explicit plan and approval".to_string(),
                    summary: format!("destroy '{target}'"),
                },
            },
            ProposedAction::ExternalWrite { target } => ApprovalDecision::RequiresApproval {
                reason: "writing outside project workspace requires explicit approval".to_string(),
                summary: format!("write external target '{target}'"),
            },
        }
    }
}
