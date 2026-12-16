//! Canonical starter-document creation & AI proposal base-document resolution (`S2-3`).
//!
//! Unifies `build_starter_document` (previously duplicated in `ai_service/mod.rs`) and
//! `load_or_build_proposal_base_doc` (previously in `workspace_service/proposal_commit.rs`).

use std::collections::BTreeMap;

use p2a_ports::{DocumentReadPort, PortError};
use p2a_schema::layout::LayoutOverrides;
use p2a_schema::profiles::DocumentProfiles;
use p2a_schema::{
    canonicalize_document, ArchitectureDocument, ArchitecturePage, DocumentMeta, FlowDirection,
    Topology, CURRENT_SCHEMA_VERSION, CURRENT_SPEC_REVISION,
};

use crate::ai_service::AiProposalPreview;
use crate::ApplicationError;

/// Shared single-owner service resolving or synthesizing canonical AI starter/base documents.
#[derive(Debug, Default, Clone, Copy)]
pub struct ProposalBaseDocService;

impl ProposalBaseDocService {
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

    /// Loads an existing workspace document by `document_id`, or synthesizes a clean starter
    /// base document when committing an initial `expected_revision == 0` AI creation proposal.
    pub fn load_or_build_base_doc(
        doc_reads: &dyn DocumentReadPort,
        document_id: &str,
        preview: &AiProposalPreview,
        expected_revision: u64,
    ) -> Result<(ArchitectureDocument, bool), ApplicationError> {
        match doc_reads
            .get_document(document_id)
            .map_err(ApplicationError::Port)?
        {
            Some(existing) => Ok((existing, false)),
            None if expected_revision == 0
                && preview.provenance.base_document_revision == 0
                && preview.provenance.document_id == document_id =>
            {
                let title = preview
                    .proposed_document
                    .as_ref()
                    .map(|d| d.meta.title.as_str())
                    .unwrap_or("AI Generated Architecture");
                let starter = Self::build_starter_document(
                    document_id,
                    title,
                    &preview.provenance.page_id,
                    "Main Architecture",
                );
                Ok((starter, true))
            }
            None => Err(ApplicationError::Port(PortError::not_found(format!(
                "document '{document_id}' not found"
            )))),
        }
    }
}
