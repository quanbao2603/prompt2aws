//! Document CRUD, topology inspection, catalog search, layout summary, and workspace export MCP tools.

use std::path::Path;

use p2a_application::{
    CreateFromSampleRequest, ExportArchitectureRequest, ExportFormat, RenderArchitectureRequest,
};
use p2a_ports::CancellationCheck;
use p2a_schema::fingerprint_topology;
use serde_json::{json, Value};

use crate::protocol::rpc_framing::{map_app_err_to_rpc, unix_now_secs};
use crate::protocol::McpSession;
use crate::tools::{
    CreateDocumentArgs, ExportArchitectureArgs, GetTopologyArgs, ListDocumentsArgs,
    RenderLayoutSummaryArgs, SearchCatalogArgs,
};

impl McpSession {
    pub(crate) fn tool_list_documents(
        &self,
        args: ListDocumentsArgs,
    ) -> Result<Value, (i32, String)> {
        let docs = self
            .services
            .workspace()
            .list_documents()
            .map_err(|e| (-32000, e.to_string()))?;
        let total = docs.len();
        let offset = args.offset.unwrap_or(0).min(total);
        let limit = args.limit.unwrap_or(50).clamp(1, 200);
        let page: Vec<_> = docs.into_iter().skip(offset).take(limit).collect();
        Ok(json!({
            "documents": page,
            "pagination": { "total": total, "offset": offset, "limit": limit }
        }))
    }

    pub(crate) fn tool_get_topology(&self, args: GetTopologyArgs) -> Result<Value, (i32, String)> {
        let doc = self.open_document_or_not_found(&args.document_id)?;
        let page = match args.page_id.as_deref() {
            Some(pid) => doc.pages.iter().find(|p| p.id == pid),
            None => doc.pages.first(),
        }
        .ok_or_else(|| (-32004, "target page not found".to_string()))?;
        let topo_fp = fingerprint_topology(&doc).map_err(|e| (-32000, e.to_string()))?;

        // Strictly omit layout_overrides and raw projections.drawio XML!
        Ok(json!({
            "document_id": doc.meta.id,
            "document_revision": doc.document_revision,
            "page_id": page.id,
            "topology_fingerprint": topo_fp,
            "topology": page.topology
        }))
    }

    pub(crate) fn tool_search_catalog(&self, args: SearchCatalogArgs) -> Value {
        let limit = args.limit.unwrap_or(15).clamp(1, 50);
        let hits = self.services.catalog.search(&args.query, limit);
        json!({ "results": hits })
    }

    pub(crate) fn tool_create_document(
        &self,
        args: CreateDocumentArgs,
    ) -> Result<Value, (i32, String)> {
        let now = unix_now_secs();
        let sample_id = args
            .sample_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("blank")
            .to_string();
        let ws = self.services.workspace();
        let outcome = self
            .services
            .samples
            .create_from_sample(
                &ws,
                CreateFromSampleRequest {
                    sample_id,
                    document_id: args.document_id,
                    title: args.title,
                },
                &self.actor(),
                now,
            )
            .map_err(map_app_err_to_rpc)?;

        Ok(json!({
            "status": "created",
            "document": outcome.summary,
            "version": outcome.version,
            "actor": self.actor().audit_label()
        }))
    }

    pub(crate) fn tool_export_architecture(
        &self,
        args: ExportArchitectureArgs,
        cancel: &dyn CancellationCheck,
    ) -> Result<Value, (i32, String)> {
        let doc = self.open_document_or_not_found(&args.document_id)?;
        let format = match args.format.trim().to_ascii_lowercase().as_str() {
            "svg" => ExportFormat::Svg,
            "png" => ExportFormat::Png,
            "drawio" => ExportFormat::Drawio,
            "mermaid" => ExportFormat::Mermaid,
            other => return Err((-32602, format!("unsupported export format '{other}'"))),
        };

        let res = self
            .services
            .export_architecture(
                &doc,
                &ExportArchitectureRequest {
                    format,
                    page_id: args.page_id,
                    ..Default::default()
                },
                cancel,
            )
            .map_err(map_app_err_to_rpc)?;

        // Strictly confine output inside workspace allowlist and write atomically.
        let written_path =
            (self.export_writer)(Path::new(&args.out_relative_path), &res.output.bytes)
                .map_err(|e| (-32003, e))?;

        self.audit(
            Some(&doc.meta.id),
            "mcp_export_architecture",
            "succeeded",
            json!({
                "format": res.output.format,
                "out_relative_path": args.out_relative_path,
                "byte_len": res.output.bytes.len()
            }),
            unix_now_secs(),
        )?;

        Ok(json!({
            "status": "exported",
            "format": res.output.format,
            "byte_len": res.output.bytes.len(),
            "output_path": written_path.to_string_lossy(),
            "provenance": res.output.provenance
        }))
    }

    pub(crate) fn tool_render_layout_summary(
        &self,
        args: RenderLayoutSummaryArgs,
        cancel: &dyn CancellationCheck,
    ) -> Result<Value, (i32, String)> {
        let doc = self.open_document_or_not_found(&args.document_id)?;
        let mut render_req = RenderArchitectureRequest {
            page_id: args.page_id,
            ..Default::default()
        };
        render_req.validator_options.strict_aws = args.strict_aws;
        let rendered = self
            .services
            .render_architecture(&doc, &render_req, cancel)
            .map_err(map_app_err_to_rpc)?;

        let pages: Vec<Value> = rendered
            .layouts
            .iter()
            .map(|l| {
                json!({
                    "page_id": l.page_id,
                    "bounds": l.bounds,
                    "topology_fingerprint": l.topology_fingerprint,
                    "stats": l.stats,
                    "quality": l.quality,
                    "container_count": l.containers.len(),
                    "node_count": l.nodes.len(),
                    "edge_count": l.edges.len()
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
}
