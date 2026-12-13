//! Document CRUD, topology inspection, catalog search, layout summary, and workspace export MCP tools.

use std::path::Path;

use p2a_application::{
    CanonicalExportFormat, CreateFromSampleRequest, DocumentExportRequest,
    ExportArchitectureRequest, ExportArchitectureService, ExportFormat, RenderArchitectureRequest,
};
use p2a_ports::CancellationCheck;
use p2a_schema::fingerprint_topology;
use p2a_schema::layout::{EdgeRoutingStyle, ThemePreset};
use serde_json::{json, Map, Value};

use crate::handlers::topology_paging::{paginate_topology_section, summarize_page_metadata};
use crate::protocol::budget::{
    decode_cursor, hash_filter_parts, insert_next_cursor, paginate_slice,
    whitelist_document_summary, whitelist_provenance, whitelist_version_summary,
    DEFAULT_LIST_PAGE_SIZE, MAX_LIST_PAGE_SIZE,
};
use crate::protocol::rpc_framing::{unix_now_secs, ToolExecError};
use crate::protocol::McpExecutionContext;
use crate::tools::{
    CreateDocumentArgs, DuplicateDocumentArgs, ExportArchitectureArgs, GetTopologyArgs,
    ListDocumentsArgs, ListPagesArgs, RenderLayoutSummaryArgs, SearchCatalogArgs,
};

impl McpExecutionContext {
    pub(crate) fn tool_list_documents(
        &self,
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

        let mut docs = self
            .shared
            .services
            .workspace()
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

    pub(crate) fn tool_get_topology(&self, args: GetTopologyArgs) -> Result<Value, ToolExecError> {
        let doc = self.open_document_or_not_found(&args.document_id)?;
        let page = match args.page_id.as_deref() {
            Some(pid) => doc.pages.iter().find(|p| p.id == pid),
            None => doc.pages.first(),
        }
        .ok_or_else(|| ToolExecError::not_found("PAGE_NOT_FOUND", "target page not found"))?;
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
            args.section.as_deref(),
            args.cursor.as_deref(),
            args.limit,
            "p2a_get_topology",
            &[&doc.meta.id, &page.id],
        )?;
        obj.append(&mut paged);
        Ok(Value::Object(obj))
    }

    pub(crate) fn tool_list_pages(&self, args: ListPagesArgs) -> Result<Value, ToolExecError> {
        let doc = self.open_document_or_not_found(&args.document_id)?;
        let pages: Vec<Value> = doc.pages.iter().map(summarize_page_metadata).collect();
        Ok(json!({
            "document_id": doc.meta.id,
            "document_revision": doc.document_revision,
            "page_count": pages.len(),
            "pages": pages
        }))
    }

    pub(crate) fn tool_duplicate_document(
        &self,
        args: DuplicateDocumentArgs,
    ) -> Result<Value, ToolExecError> {
        let now = unix_now_secs();
        let outcome = self
            .shared
            .services
            .samples
            .save_document_copy(
                &self.shared.services.workspace(),
                &args.document_id,
                args.title.as_deref(),
                &self.actor,
                now,
            )
            .map_err(ToolExecError::from_app_err)?;
        Ok(json!({
            "status": "duplicated",
            "source_document_id": args.document_id,
            "document": whitelist_document_summary(&outcome.summary),
            "version": whitelist_version_summary(&outcome.version),
            "actor": self.actor.audit_label()
        }))
    }

    pub(crate) fn tool_search_catalog(&self, args: SearchCatalogArgs) -> Value {
        let limit = args.limit.unwrap_or(15).clamp(1, 50);
        let hits = self.shared.services.catalog.search(&args.query, limit);
        json!({ "results": hits })
    }

    pub(crate) fn tool_create_document(
        &self,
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
        let outcome = self
            .shared
            .services
            .create_from_sample_create_only(
                CreateFromSampleRequest {
                    sample_id,
                    document_id: args.document_id,
                    title: args.title,
                },
                &self.actor,
                now,
            )
            .map_err(ToolExecError::from_app_err)?;

        Ok(json!({
            "status": "created",
            "document": whitelist_document_summary(&outcome.summary),
            "version": whitelist_version_summary(&outcome.version),
            "actor": self.actor.audit_label()
        }))
    }

    pub(crate) fn tool_export_architecture(
        &self,
        args: ExportArchitectureArgs,
        cancel: &dyn CancellationCheck,
    ) -> Result<Value, ToolExecError> {
        let rel_path = self.check_export_path(&args.out_relative_path)?;
        let doc = self.open_document_or_not_found(&args.document_id)?;
        let theme = parse_theme_preset(args.theme.as_deref())?;
        let edge_routing = parse_edge_routing(args.edge_routing.as_deref())?;
        let scale = args.scale.unwrap_or(1.0);
        let fmt_key = args.format.trim().to_ascii_lowercase();
        let snap = self.shared.services.catalog.snapshot();
        let exporter = ExportArchitectureService::new(&snap);

        let output = match fmt_key.as_str() {
            "yaml" | "json" | "drawio_multipage" => {
                let canon_fmt = match fmt_key.as_str() {
                    "yaml" => CanonicalExportFormat::Yaml,
                    "json" => CanonicalExportFormat::Json,
                    _ => CanonicalExportFormat::DrawioMultipage,
                };
                if theme != ThemePreset::AwsOfficial {
                    return Err(ToolExecError::invalid_input(
                        "UNSUPPORTED_OPTION",
                        format!("format '{fmt_key}' supports only the default aws_official theme"),
                    ));
                }
                if edge_routing != EdgeRoutingStyle::Orthogonal {
                    return Err(ToolExecError::invalid_input(
                        "UNSUPPORTED_OPTION",
                        format!(
                            "format '{fmt_key}' supports only the default orthogonal edge_routing"
                        ),
                    ));
                }
                let res = exporter
                    .export_document_with_scale(
                        &doc,
                        &DocumentExportRequest {
                            format: canon_fmt,
                            theme,
                            strict_aws: args.strict_aws.unwrap_or(false),
                            block_on_errors: args.block_on_errors.unwrap_or(false),
                        },
                        scale,
                        cancel,
                    )
                    .map_err(ToolExecError::from_app_err)?;
                res.output
            }
            "svg" | "png" | "drawio" | "drawio_xml" | "drawio-xml" | "mermaid" => {
                let format = match fmt_key.as_str() {
                    "svg" => ExportFormat::Svg,
                    "png" => ExportFormat::Png,
                    "drawio" | "drawio_xml" | "drawio-xml" => ExportFormat::Drawio,
                    _ => ExportFormat::Mermaid,
                };
                if format == ExportFormat::Png {
                    if !scale.is_finite() || !(1.0..=4.0).contains(&scale) {
                        return Err(ToolExecError::invalid_input(
                            "UNSUPPORTED_OPTION",
                            "png scale factor must be finite and within 1.0..=4.0",
                        ));
                    }
                } else if matches!(format, ExportFormat::Mermaid | ExportFormat::Drawio)
                    && theme != ThemePreset::AwsOfficial
                {
                    return Err(ToolExecError::invalid_input(
                        "UNSUPPORTED_OPTION",
                        format!("format '{fmt_key}' supports only the default aws_official theme"),
                    ));
                }
                if format == ExportFormat::Mermaid && edge_routing != EdgeRoutingStyle::Orthogonal {
                    return Err(ToolExecError::invalid_input(
                        "UNSUPPORTED_OPTION",
                        format!(
                            "format '{fmt_key}' supports only the default orthogonal edge_routing"
                        ),
                    ));
                }
                let assets = self.shared.services.catalog.icon_asset_provider();
                let mut req = ExportArchitectureRequest {
                    format,
                    page_id: args.page_id,
                    theme,
                    edge_routing,
                    ..Default::default()
                };
                req.validator_options.strict_aws = args.strict_aws.unwrap_or(false);
                exporter
                    .export_with_explicit_scale(&doc, &req, Some(scale), &assets, cancel)
                    .map_err(ToolExecError::from_app_err)?
                    .output
            }
            other => {
                return Err(ToolExecError::invalid_input(
                    "UNSUPPORTED_FORMAT",
                    format!("unsupported export format '{other}'"),
                ))
            }
        };

        // Strictly confine output inside workspace allowlist and write atomically.
        // Never return absolute OS filesystem paths; return strictly workspace-relative paths.
        let rel_path = self.check_export_path(&rel_path)?;
        let _written_abs_path = (self.shared.export_writer)(Path::new(&rel_path), &output.bytes)
            .map_err(|e| ToolExecError::policy_denied("PATH_TRAVERSAL_BLOCKED", e))?;

        self.audit(
            Some(&doc.meta.id),
            "mcp_export_architecture",
            "succeeded",
            json!({
                "format": output.format,
                "relative_path": rel_path,
                "byte_len": output.bytes.len(),
                "theme": theme,
                "edge_routing": edge_routing,
                "scale": scale
            }),
            unix_now_secs(),
        )?;

        Ok(json!({
            "status": "exported",
            "format": output.format,
            "byte_len": output.bytes.len(),
            "theme": theme,
            "edge_routing": edge_routing,
            "scale": scale,
            "relative_path": rel_path,
            "output_path": rel_path,
            "provenance": whitelist_provenance(json!(output.provenance))
        }))
    }

    pub(crate) fn tool_render_layout_summary(
        &self,
        args: RenderLayoutSummaryArgs,
        cancel: &dyn CancellationCheck,
    ) -> Result<Value, ToolExecError> {
        let doc = self.open_document_or_not_found(&args.document_id)?;
        let mut render_req = RenderArchitectureRequest {
            page_id: args.page_id,
            ..Default::default()
        };
        render_req.validator_options.strict_aws = args.strict_aws;
        let rendered = self
            .shared
            .services
            .render_architecture(&doc, &render_req, cancel)
            .map_err(ToolExecError::from_app_err)?;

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

pub(crate) fn parse_theme_preset(raw: Option<&str>) -> Result<ThemePreset, ToolExecError> {
    match raw
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        None | Some("aws_official" | "aws-official" | "default") => Ok(ThemePreset::AwsOfficial),
        Some("minimal_bw" | "minimal-bw") => Ok(ThemePreset::MinimalBw),
        Some("dark") => Ok(ThemePreset::Dark),
        Some(other) => Err(ToolExecError::invalid_input(
            "UNSUPPORTED_OPTION",
            format!("unknown theme preset '{other}'; expected aws_official, minimal_bw, or dark"),
        )),
    }
}

pub(crate) fn parse_edge_routing(raw: Option<&str>) -> Result<EdgeRoutingStyle, ToolExecError> {
    match raw
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        None | Some("orthogonal") => Ok(EdgeRoutingStyle::Orthogonal),
        Some("smooth_step" | "smooth-step") => Ok(EdgeRoutingStyle::SmoothStep),
        Some("bezier") => Ok(EdgeRoutingStyle::Bezier),
        Some("straight") => Ok(EdgeRoutingStyle::Straight),
        Some(other) => Err(ToolExecError::invalid_input(
            "UNSUPPORTED_OPTION",
            format!(
                "unknown edge_routing '{other}'; expected orthogonal, smooth_step, smooth-step, bezier, or straight"
            ),
        )),
    }
}
