//! Document, proposal, export, import, and visual preview handlers.

pub(crate) mod export_bundle;
pub(crate) mod import_preview;
pub(crate) mod pages;
pub(crate) mod proposals;
pub(crate) mod topology_paging;
pub(crate) mod versions;
pub(crate) mod visual_preview;
pub(crate) mod visual_preview_target;

mod documents_lib;
pub(crate) use documents_lib::{
    create_document, duplicate_document, get_topology, list_documents, list_pages,
    render_layout_summary, search_catalog,
};
