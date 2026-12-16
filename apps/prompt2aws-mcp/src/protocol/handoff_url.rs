//! Inbound React Router fragment URL formatting for Web Canvas deep-link handoff (`S2-4`, `ADR-020`).
//!
//! Core `p2a-application::RuntimeHandoffService` validates loopback host/port/IDs and returns
//! [`WebHandoffTarget`]; inbound adapters format frontend-specific `#doc=...&page=...&proposal=...`
//! fragments cleanly without leaking UI routing conventions into `p2a-application`.

use p2a_application::{
    percent_encode_rfc3986, ApplicationError, LoopbackRuntimeDescriptor, RuntimeHandoffService,
    WebHandoffTarget,
};

/// Formats a validated [`WebHandoffTarget`] into a Local Web Canvas React Router URL.
pub fn format_web_canvas_handoff_url(target: &WebHandoffTarget) -> String {
    let base = target.base_url.trim_end_matches('/');
    match (
        target.doc_id.as_deref(),
        target.page_id.as_deref(),
        target.proposal_id.as_deref(),
    ) {
        (Some(d), Some(pg), Some(p)) => format!(
            "{base}/#doc={}&page={}&proposal={}",
            percent_encode_rfc3986(d),
            percent_encode_rfc3986(pg),
            percent_encode_rfc3986(p)
        ),
        (Some(d), Some(pg), None) => format!(
            "{base}/#doc={}&page={}",
            percent_encode_rfc3986(d),
            percent_encode_rfc3986(pg)
        ),
        (Some(d), None, Some(p)) => format!(
            "{base}/#doc={}&proposal={}",
            percent_encode_rfc3986(d),
            percent_encode_rfc3986(p)
        ),
        (Some(d), None, None) => format!("{base}/#doc={}", percent_encode_rfc3986(d)),
        (None, _, Some(p)) => format!("{base}/#proposal={}", percent_encode_rfc3986(p)),
        (None, _, None) => format!("{base}/"),
    }
}

/// Validates `descriptor` and identifiers through `RuntimeHandoffService` and formats the
/// Web Canvas handoff URL (`#doc=...&page=...&proposal=...`).
pub fn build_web_canvas_handoff_url(
    descriptor: &LoopbackRuntimeDescriptor,
    doc_id: Option<&str>,
    page_id: Option<&str>,
    proposal_id: Option<&str>,
) -> Result<String, ApplicationError> {
    let target =
        RuntimeHandoffService::target_for_descriptor(descriptor, doc_id, page_id, proposal_id)?;
    Ok(format_web_canvas_handoff_url(&target))
}
