//! Scoped per-page prompt slicing and scratch document construction.

use p2a_schema::{
    ArchitectureDocument, ArchitecturePage, DocumentMeta, FlowDirection, Topology, ValidationIssue,
};
use p2a_security_core::{sanitize_untrusted_context, Redactor};

use crate::long_spec::analyzer::SpecAnalysis;
use crate::long_spec::blueprint::{ArchitectureBlueprint, PlannedPage};
use crate::prompt::{SCOPED_PAGE_SYNTHESIS_NOTE, TRUNCATION_RECOVERY_NOTE};

pub(super) fn build_page_pass_prompt(
    pass: u8,
    max_passes: u8,
    scoped_prompt: &str,
    planned: &PlannedPage,
    feedback_errors: &[ValidationIssue],
    truncated_note: bool,
) -> String {
    let mut prompt_for_pass = if pass > 1 {
        let err_lines: Vec<String> = feedback_errors
            .iter()
            .take(5)
            .map(|i| format!("- [{}] {}: {}", i.code, i.path, i.message))
            .collect();
        format!(
            "[RETRY PASS {pass}/{max_passes} — MUST EMIT NON-EMPTY OPERATIONS]\nFix ALL errors from previous pass:\n{}\nStart `operations` with `add_container` (`aws_cloud`) + `add_node` for [{}] + `add_edge`.\n\n{scoped_prompt}{SCOPED_PAGE_SYNTHESIS_NOTE}\n\nPASS RECOVERY REMINDER: `WIRE CONTEXT.topology` is STILL EMPTY on this scratch page. Emit a COMPLETE replacement `TopologyPatch` (`add_container` + `add_node` for [{}] + `add_edge`) fixing ALL errors above (move any forbidden Global/Regional node out of subnets into `aws_cloud`, `aws_account`, or `region`).",
            err_lines.join("\n"),
            planned.estimated_services.join(", "),
            planned.estimated_services.join(", "),
        )
    } else {
        format!("{scoped_prompt}{SCOPED_PAGE_SYNTHESIS_NOTE}")
    };
    if truncated_note {
        prompt_for_pass.push_str(TRUNCATION_RECOVERY_NOTE);
    }
    prompt_for_pass
}

pub(super) fn build_scoped_page_prompt(
    prompt: &str,
    analysis: &SpecAnalysis,
    blueprint: &ArchitectureBlueprint,
    planned: &PlannedPage,
    max_context_bytes: usize,
) -> String {
    let redactor = Redactor::new();
    let cap = max_context_bytes.max(4096) / 2;
    let mut out = format!(
        "TARGET PAGE: {} ({}) | FOCUS: {}\nEXPECTED SERVICES: [{}]\n",
        planned.page_id,
        planned.page_name,
        planned.tier_focus,
        planned.estimated_services.join(", ")
    );
    let mut wrote_req_hdr = false;
    for r in blueprint
        .requirements
        .iter()
        .filter(|r| r.target_page_id == planned.page_id)
    {
        let line = format!(
            "- {} ({:?}): {} [{}]\n",
            r.id,
            r.priority,
            r.title,
            r.expected_services.join(", ")
        );
        if out.len() + line.len() + 32 >= cap {
            break;
        }
        if !wrote_req_hdr {
            out.push_str("REQUIREMENTS FOR THIS PAGE:\n");
            wrote_req_hdr = true;
        }
        out.push_str(&line);
    }
    let mut boundaries: Vec<String> = planned.shared_boundary_refs.clone();
    for l in &blueprint.cross_page_links {
        if l.from_page == planned.page_id || l.to_page == planned.page_id {
            boundaries.push(format!(
                "{}:{}->{}:{}({})",
                l.from_page, l.from_service, l.to_page, l.to_service, l.protocol
            ));
        }
    }
    if !boundaries.is_empty() {
        out.push_str(&format!(
            "CROSS-PAGE BOUNDARY METADATA (DO NOT CREATE CROSS-PAGE EDGES): [{}]\n",
            boundaries.join("; ")
        ));
    }
    out.push_str("SCOPED SPEC SECTIONS:\n");
    for (indices, limit) in [
        (planned.section_indices.clone(), 2400usize),
        ((0..analysis.sections.len()).collect(), 1200usize),
    ] {
        let mut appended = 0usize;
        for sec_idx in indices {
            let Some(sec) = analysis.sections.get(sec_idx) else {
                continue;
            };
            let (clean, _) = redactor.redact_text(sec.slice(prompt));
            let block = format!(
                "### [{}] {}\n{}\n",
                sec.index,
                sec.heading,
                sanitize_untrusted_context(&clean, limit)
            );
            if out.len() + block.len() > cap {
                if appended == 0 && limit == 1200 && cap > out.len() + 64 {
                    let avail = cap.saturating_sub(out.len() + 32).min(600);
                    out.push_str(&format!(
                        "### [{}] {}\n{}\n",
                        sec.index,
                        sec.heading,
                        sanitize_untrusted_context(&clean, avail)
                    ));
                }
                break;
            }
            out.push_str(&block);
            appended += 1;
        }
        if appended > 0 {
            break;
        }
    }
    out
}

pub(super) fn build_scratch_doc(
    doc_id: &str,
    title: &str,
    planned: &PlannedPage,
) -> ArchitectureDocument {
    ArchitectureDocument {
        schema_version: p2a_schema::CURRENT_SCHEMA_VERSION,
        spec_revision: p2a_schema::CURRENT_SPEC_REVISION.to_string(),
        document_revision: 0,
        meta: DocumentMeta {
            id: doc_id.into(),
            title: title.into(),
            description: None,
            default_region: Some("us-east-1".into()),
            aws_account_alias: None,
            catalog_ref: None,
            tags: Vec::new(),
        },
        pages: vec![ArchitecturePage {
            id: planned.page_id.clone(),
            name: planned.page_name.clone(),
            direction: FlowDirection::Lr,
            profiles: Vec::new(),
            topology: Topology::default(),
            layout_overrides: Default::default(),
            projections: Default::default(),
        }],
        profiles: Default::default(),
        extensions: Default::default(),
    }
}
