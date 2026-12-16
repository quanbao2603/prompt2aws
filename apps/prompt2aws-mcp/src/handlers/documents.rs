//! Document CRUD, topology inspection, catalog search, layout summary, and workspace export MCP tools.

use p2a_application::{
    CreateFromSampleRequest, DocumentCommands, DocumentQueries, RenderArchitectureRequest,
    RenderExportFacade,
};
use p2a_ports::{ApprovalActor, CancellationCheck};
use p2a_schema::{fingerprint_topology, ArchitectureDocument};
use serde_json::{json, Map, Value};

use crate::handlers::topology_paging::{paginate_topology_section, summarize_page_metadata};
use crate::protocol::budget::{
    decode_cursor, hash_filter_parts, insert_next_cursor, paginate_slice,
    whitelist_document_summary, whitelist_version_summary, DEFAULT_LIST_PAGE_SIZE,
    MAX_LIST_PAGE_SIZE,
};
use crate::protocol::rpc_framing::{unix_now_secs, ToolExecError};
use crate::tools::{
    CreateDocumentArgs, DuplicateDocumentArgs, GetTopologyArgs, ListDocumentsArgs, ListPagesArgs,
    RenderLayoutSummaryArgs, SearchCatalogArgs, TopologySectionArg,
};

pub(crate) fn open_document_or_not_found(
    queries: &DocumentQueries<'_>,
    document_id: &str,
) -> Result<ArchitectureDocument, ToolExecError> {
    queries
        .get_document(document_id)
        .map_err(ToolExecError::from_app_err)?
        .ok_or_else(|| {
            ToolExecError::not_found(
                "DOC_NOT_FOUND",
                format!("document '{document_id}' not found"),
            )
        })
}

pub(crate) fn list_documents(
    queries: &DocumentQueries<'_>,
    args: ListDocumentsArgs,
) -> Result<Value, ToolExecError> {
    if args.cursor.is_some() && args.offset.is_some() {
        return Err(ToolExecError::invalid_input(
            "INVALID_PAGINATION",
            "cannot combine 'cursor' and 'offset' parameters",
        ));
    }
    let limit = args
        .limit
        .unwrap_or(DEFAULT_LIST_PAGE_SIZE)
        .clamp(1, MAX_LIST_PAGE_SIZE);
    let filter_hash = hash_filter_parts(&["p2a_list_documents", &limit.to_string()]);
    let offset = match args.cursor.as_deref() {
        Some(c) => decode_cursor(c, "p2a_list_documents", &filter_hash)
            .map_err(|(_, m)| ToolExecError::invalid_input("INVALID_CURSOR", m))?,
        None => args.offset.unwrap_or(0),
    };

    let mut docs = queries
        .list_documents()
        .map_err(ToolExecError::from_app_err)?;
    docs.sort_by(|a, b| a.id.cmp(&b.id));
    let total = docs.len();
    let start = offset.min(total);
    let (page, next_cursor) =
        paginate_slice(&docs, start, limit, "p2a_list_documents", &filter_hash);
    let safe_docs: Vec<Value> = page.iter().map(whitelist_document_summary).collect();

    let mut obj = serde_json::Map::new();
    obj.insert("documents".to_string(), Value::Array(safe_docs));
    insert_next_cursor(&mut obj, next_cursor.as_deref());
    obj.insert(
        "pagination".to_string(),
        json!({
            "total": total,
            "offset": start,
            "limit": limit,
            "has_more": next_cursor.is_some(),
            "next_cursor": next_cursor
        }),
    );
    Ok(Value::Object(obj))
}

pub(crate) fn get_topology(
    queries: &DocumentQueries<'_>,
    args: GetTopologyArgs,
) -> Result<Value, ToolExecError> {
    let doc = open_document_or_not_found(queries, &args.document_id)?;
    let page = match args.page_id.as_deref() {
        Some(pid) => doc.pages.iter().find(|p| p.id == pid),
        None => doc.pages.first(),
    }
    .ok_or_else(|| {
        let page_ids: Vec<&str> = doc.pages.iter().map(|p| p.id.as_str()).collect();
        ToolExecError::not_found("PAGE_NOT_FOUND", "target page not found").with_recovery(
            "Target page_id does not exist on this document. Pick one of available_page_ids or call p2a_list_pages.",
            Some("p2a_list_pages"),
            Some(json!({
                "document_id": doc.meta.id,
                "available_page_ids": page_ids
            })),
        )
    })?;
    let topo_fp = fingerprint_topology(&doc)
        .map_err(|e| ToolExecError::internal("FINGERPRINT_ERROR", e.to_string()))?;

    let pages_meta: Vec<Value> = doc.pages.iter().map(summarize_page_metadata).collect();
    let mut obj = Map::new();
    obj.insert("document_id".to_string(), json!(doc.meta.id));
    obj.insert(
        "document_revision".to_string(),
        json!(doc.document_revision),
    );
    obj.insert("page_id".to_string(), json!(page.id));
    obj.insert("page_metadata".to_string(), summarize_page_metadata(page));
    obj.insert("pages".to_string(), Value::Array(pages_meta));
    obj.insert("topology_fingerprint".to_string(), json!(topo_fp));

    // Strictly omit layout_overrides and raw projections.drawio XML!
    let mut paged = paginate_topology_section(
        &page.topology,
        args.section.map(TopologySectionArg::as_str),
        args.cursor.as_deref(),
        args.limit,
        "p2a_get_topology",
        &[&doc.meta.id, &page.id],
    )?;
    obj.append(&mut paged);
    Ok(Value::Object(obj))
}

pub(crate) fn list_pages(
    queries: &DocumentQueries<'_>,
    args: ListPagesArgs,
) -> Result<Value, ToolExecError> {
    let doc = open_document_or_not_found(queries, &args.document_id)?;
    let pages: Vec<Value> = doc.pages.iter().map(summarize_page_metadata).collect();
    Ok(json!({
        "document_id": doc.meta.id,
        "document_revision": doc.document_revision,
        "page_count": pages.len(),
        "pages": pages
    }))
}

pub(crate) fn duplicate_document(
    commands: &DocumentCommands<'_>,
    actor: &ApprovalActor,
    args: DuplicateDocumentArgs,
) -> Result<Value, ToolExecError> {
    let now = unix_now_secs();
    let outcome = commands
        .save_document_copy(&args.document_id, args.title.as_deref(), actor, now)
        .map_err(ToolExecError::from_app_err)?;
    Ok(json!({
        "status": "duplicated",
        "source_document_id": args.document_id,
        "document": whitelist_document_summary(&outcome.summary),
        "version": whitelist_version_summary(&outcome.version),
        "actor": actor.audit_label()
    }))
}

pub(crate) fn search_catalog(queries: &DocumentQueries<'_>, args: SearchCatalogArgs) -> Value {
    let limit = args.limit.unwrap_or(15).clamp(1, 50);
    let hits = queries.search_catalog(&args.query, limit);
    json!({ "results": hits })
}

pub(crate) fn create_document(
    commands: &DocumentCommands<'_>,
    actor: &ApprovalActor,
    args: CreateDocumentArgs,
) -> Result<Value, ToolExecError> {
    let now = unix_now_secs();
    let sample_id = args
        .sample_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("blank")
        .to_string();
    let outcome = commands
        .create_from_sample_create_only(
            CreateFromSampleRequest {
                sample_id,
                document_id: args.document_id,
                title: args.title,
            },
            actor,
            now,
        )
        .map_err(ToolExecError::from_app_err)?;

    Ok(json!({
        "status": "created",
        "document": whitelist_document_summary(&outcome.summary),
        "version": whitelist_version_summary(&outcome.version),
        "actor": actor.audit_label()
    }))
}

pub(crate) fn render_layout_summary(
    queries: &DocumentQueries<'_>,
    render_export: &RenderExportFacade<'_>,
    args: RenderLayoutSummaryArgs,
    cancel: &dyn CancellationCheck,
) -> Result<Value, ToolExecError> {
    let doc = open_document_or_not_found(queries, &args.document_id)?;
    let mut render_req = RenderArchitectureRequest {
        page_id: args.page_id,
        ..Default::default()
    };
    render_req.validator_options.strict_aws = args.strict_aws;
    let rendered = render_export
        .render_architecture(&doc, &render_req, cancel)
        .map_err(ToolExecError::from_app_err)?;

    let pages: Vec<Value> = rendered
        .layouts
        .iter()
        .map(|l| {
            let preview_nodes: Vec<Value> = doc
                .pages
                .iter()
                .find(|p| p.id == l.page_id)
                .map(|p| {
                    p.topology
                        .nodes
                        .iter()
                        .take(10)
                        .map(|n| {
                            json!({
                                "id": n.id,
                                "label": n.label,
                                "service": n.catalog_ref.as_ref().map(|c| c.entry_id.as_str())
                            })
                        })
                        .collect()
                })
                .unwrap_or_default();
            json!({
                "page_id": l.page_id,
                "mode": "layout_summary",
                "bounds": l.bounds,
                "topology_fingerprint": l.topology_fingerprint,
                "stats": l.stats,
                "quality": l.quality,
                "container_count": l.containers.len(),
                "node_count": l.nodes.len(),
                "edge_count": l.edges.len(),
                "element_preview": preview_nodes
            })
        })
        .collect();
    Ok(json!({
        "document_id": doc.meta.id,
        "document_revision": doc.document_revision,
        "validation_errors": rendered.validation.errors().count(),
        "validation_warnings": rendered.validation.warnings().count(),
        "pages": pages
    }))
}
