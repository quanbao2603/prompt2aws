//! Default application-layer approval policy implementing `PolicyPort` (`AGENTS.md` §8 & §10, `P1-3`).
//!
//! Policy implementations belong in `p2a-application`, never in `p2a-ports`, so ports stay pure
//! contracts without embedded business rules.

use p2a_ports::{ApprovalActor, ApprovalDecision, PolicyPort, ProposedAction};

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
                summary: format!(
                    "delete container '{container_id}' with {descendant_count} children"
                ),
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
            ProposedAction::DeleteDocument { document_id } => ApprovalDecision::RequiresApproval {
                reason: "deleting a persisted document removes its topology and version history"
                    .to_string(),
                summary: format!("delete document '{document_id}'"),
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
                    reason: "cloud destroy is destructive and requires explicit plan and approval"
                        .to_string(),
                    summary: format!("destroy '{target}'"),
                },
            },
            ProposedAction::ExternalWrite { target } => ApprovalDecision::RequiresApproval {
                reason: "writing outside project workspace requires explicit approval".to_string(),
                summary: format!("write external target '{target}'"),
            },
            ProposedAction::DriftSyncApply { direction, target } => {
                ApprovalDecision::RequiresApproval {
                    reason: "applying bidirectional drift sync requires explicit approval".to_string(),
                    summary: format!("apply drift sync ({direction}) for '{target}'"),
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_approval_policy_denies_mcp_cloud_deploy_and_destroy_and_requires_approval_for_mutations(
    ) {
        let policy = DefaultApprovalPolicy;
        let mcp = ApprovalActor::McpAgent {
            client: "claude".to_string(),
        };
        assert!(policy
            .evaluate_approval(
                &mcp,
                &ProposedAction::CloudDestroy {
                    target: "prod-vpc".to_string(),
                },
            )
            .is_denied());
        assert!(policy
            .evaluate_approval(
                &mcp,
                &ProposedAction::CloudDeploy {
                    target: "prod-vpc".to_string(),
                },
            )
            .is_denied());
        assert!(policy
            .evaluate_approval(
                &ApprovalActor::WebUser,
                &ProposedAction::CloudDestroy {
                    target: "prod-vpc".to_string(),
                },
            )
            .requires_approval());
        assert!(policy
            .evaluate_approval(
                &ApprovalActor::CliUser,
                &ProposedAction::CommitAiProposal {
                    has_destructive_deletes: true,
                    affected_elements: 3,
                    summary: "remove subnet".to_string(),
                },
            )
            .requires_approval());
        let delete_action = ProposedAction::DeleteDocument {
            document_id: "doc_del".to_string(),
        };
        assert_eq!(
            delete_action.approval_action(),
            p2a_ports::ApprovalAction::DeleteDocument
        );
        assert_eq!(delete_action.action_name(), "delete_document");
        assert!(policy
            .evaluate_approval(&ApprovalActor::WebUser, &delete_action)
            .requires_approval());
    }
}
