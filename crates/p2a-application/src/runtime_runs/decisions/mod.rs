//! Human-in-the-loop 5-kind proposal decision executions (`ADR-013`).

mod cas_transitions;
mod doc_candidate;
mod restore_delete_drift;

use p2a_ports::{ProposalRecord, WorkspaceLeaseGuard};

use super::proposal_dtos::McpProposalDecision;
use super::token_helpers::DecisionMeta;

pub(in crate::runtime_runs) struct DecisionExecutionContext<'a> {
    pub run: &'a ProposalRecord,
    pub meta: &'a DecisionMeta<'a>,
    pub expected_doc_rev: Option<u64>,
    pub decision: McpProposalDecision,
    pub lease: Option<&'a WorkspaceLeaseGuard>,
}

pub(in crate::runtime_runs) use cas_transitions::reject_proposal_cas;
pub(in crate::runtime_runs) use doc_candidate::decide_doc_candidate_kind;
pub(in crate::runtime_runs) use restore_delete_drift::{
    decide_delete_kind, decide_drift_kind, decide_restore_kind,
};
