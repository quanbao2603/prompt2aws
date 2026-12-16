//! Human-in-the-loop 5-kind proposal decision service (`ADR-013`).

mod cas_transitions;
pub(crate) mod decision_service;
mod doc_candidate;
pub(crate) mod handoff_helpers;
mod restore_delete_drift;
pub(crate) mod token_helpers;

pub use decision_service::ProposalDecisionService;
pub(crate) use doc_candidate::{is_create_only_proposal, resolve_action_for_doc_candidate};
pub(crate) use handoff_helpers::{
    build_pending_proposal_record, check_approved_proposal_status, committed_proposal_context_json,
    compute_effective_status, count_doc_elements, extract_actor_label_from_artifact,
    extract_and_validate_proposed_doc, extract_diff_flags, extract_patch_summary,
    extract_proposal_approval_token, insert_approval_binding, load_and_check_edit_gate,
    load_proposal_for_decision, parse_approval_actor_value, PendingProposalRecordInput,
};
pub(crate) use token_helpers::build_terminal_receipt;
