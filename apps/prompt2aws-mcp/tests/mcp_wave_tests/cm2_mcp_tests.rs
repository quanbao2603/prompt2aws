//! Comprehensive Wave CM-2 (`M2-1` through `M2-4`) MCP integration & contract tests.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::Arc;

use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use base64::Engine as _;
use p2a_application::{
    AppServices, DecideProposalCasRequest, ExportArchitectureRequest, ExportFormat,
    McpProposalDecision, PngPreviewRequest,
};
use p2a_infrastructure::AppContainer;
use p2a_ports::{ApprovalActor, AtomicCancelFlag};
use p2a_schema::{parse_yaml, ArchitectureDocument};
use prompt2aws_mcp::protocol::{
    MCP_INITIALIZE_2025_06_18, META_CLIENT_CAPABILITIES_KEY, META_CLIENT_INFO_KEY,
    META_SERVER_INFO_KEY, SUPPORTED_MODERN_PROTOCOL_VERSIONS,
};
use prompt2aws_mcp::{
    parse_tool_profile, parse_toolset_spec, registered_tools, registered_tools_for_effective,
    ExportWriteFn, McpSession, McpSessionConfig, SessionLifecycleState, ToolExecutionPolicy,
    ToolProfile, MAX_RESPONSE_BYTES, MCP_MODERN_PROTOCOL_VERSION, MCP_PROTOCOL_VERSION,
    META_PROTOCOL_VERSION_KEY, SUPPORTED_PROTOCOL_VERSIONS,
};
use serde_json::{json, Value};

type TestResult = Result<(), Box<dyn std::error::Error>>;

const GOLDEN_AWS: &str =
    include_str!("../../../../fixtures/schema/aws-workload-discovery.p2a.yaml");
const SAMPLE_TF: &str = r#"
resource "aws_vpc" "main" {
  cidr_block = "10.0.0.0/16"
}
resource "aws_s3_bucket" "assets" {
  bucket = "cm2-demo-assets"
}
"#;

fn unique_temp_dir(label: &str) -> PathBuf {
    let ts = {
        static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    };
    std::env::temp_dir().join(format!("p2a_cm2_{label}_{}_{}", std::process::id(), ts))
}

fn setup_legacy_session(
    label: &str,
    config: McpSessionConfig,
) -> Result<(McpSession, Arc<AppServices>, PathBuf), Box<dyn std::error::Error>> {
    let dir = unique_temp_dir(label);
    let _ = std::fs::remove_dir_all(&dir);
    let container = AppContainer::in_memory_with_workspace(&dir)?;
    let services = container.services();
    let writer: ExportWriteFn = container.workspace_bytes_writer();
    let mut session = McpSession::with_config(services.clone(), writer, None, config);

    let init_resp = call_json(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": { "protocolVersion": MCP_INITIALIZE_2025_06_18, "clientInfo": { "name": "cm2-legacy" } }
        }),
    )?;
    assert_eq!(
        init_resp["result"]["protocolVersion"],
        MCP_INITIALIZE_2025_06_18
    );
    let notif = session.handle_line(
        &json!({ "jsonrpc": "2.0", "method": "notifications/initialized", "params": {} })
            .to_string(),
    );
    assert!(notif.is_none());
    Ok((session, services, dir))
}

fn setup_raw_session(
    label: &str,
    config: McpSessionConfig,
) -> Result<(McpSession, Arc<AppServices>, PathBuf), Box<dyn std::error::Error>> {
    let dir = unique_temp_dir(label);
    let _ = std::fs::remove_dir_all(&dir);
    let container = AppContainer::in_memory_with_workspace(&dir)?;
    let services = container.services();
    let writer: ExportWriteFn = container.workspace_bytes_writer();
    let session = McpSession::with_config(services.clone(), writer, None, config);
    Ok((session, services, dir))
}

fn call_json_raw(
    session: &mut McpSession,
    req: Value,
) -> Result<(String, Value), Box<dyn std::error::Error>> {
    let raw = session
        .handle_line(&req.to_string())
        .ok_or("expected JSON-RPC response line")?;
    let parsed: Value = serde_json::from_str(&raw)?;
    Ok((raw, parsed))
}

fn call_json(session: &mut McpSession, req: Value) -> Result<Value, Box<dyn std::error::Error>> {
    let (_, val) = call_json_raw(session, req)?;
    Ok(val)
}

fn modern_meta() -> Value {
    json!({ META_PROTOCOL_VERSION_KEY: MCP_MODERN_PROTOCOL_VERSION })
}

fn seed_golden_doc(
    services: &Arc<AppServices>,
    doc_id: &str,
) -> Result<ArchitectureDocument, Box<dyn std::error::Error>> {
    let mut doc = parse_yaml(GOLDEN_AWS)?;
    doc.meta.id = doc_id.to_string();
    services.document_commands().save_document(
        None,
        &doc,
        &ApprovalActor::CliUser,
        "cm2 seed",
        None,
        1_700_000_000,
    )?;
    Ok(doc)
}

fn build_dense_doc(
    doc_id: &str,
    node_count: usize,
) -> Result<ArchitectureDocument, Box<dyn std::error::Error>> {
    let mut doc = parse_yaml(GOLDEN_AWS)?;
    doc.meta.id = doc_id.to_string();
    let page = doc.pages.first_mut().ok_or("golden doc missing page")?;
    let template_node = page
        .topology
        .nodes
        .get(1)
        .ok_or("golden doc missing template node")?
        .clone();
    for i in 0..node_count {
        let mut cloned = template_node.clone();
        cloned.id = format!("dense_node_{i:03}");
        cloned.label = format!("Dense Edge Service Worker Node {i:03} LongLabel");
        page.topology.nodes.push(cloned);
    }
    Ok(doc)
}

fn validate_value_against_schema(
    val: &Value,
    schema: &Value,
    root_schema: &Value,
    path: &str,
) -> Result<(), String> {
    if let Some(ref_str) = schema.get("$ref").and_then(Value::as_str) {
        let target_name = ref_str
            .strip_prefix("#/definitions/")
            .ok_or_else(|| format!("{path}: unsupported $ref '{ref_str}'"))?;
        let target = root_schema
            .get("definitions")
            .and_then(|d| d.get(target_name))
            .ok_or_else(|| format!("{path}: missing definition '{target_name}'"))?;
        return validate_value_against_schema(val, target, root_schema, path);
    }

    if let Some(t) = schema.get("type") {
        let allowed_types: Vec<&str> = match t {
            Value::String(s) => vec![s.as_str()],
            Value::Array(arr) => arr.iter().filter_map(Value::as_str).collect(),
            _ => Vec::new(),
        };
        if !allowed_types.is_empty() {
            let actual_ok = allowed_types.iter().any(|expected| match *expected {
                "null" => val.is_null(),
                "boolean" => val.is_boolean(),
                "integer" => val.is_i64() || val.is_u64(),
                "number" => val.is_number(),
                "string" => val.is_string(),
                "array" => val.is_array(),
                "object" => val.is_object(),
                _ => true,
            });
            if !actual_ok {
                return Err(format!(
                    "{path}: type mismatch; expected one of {:?}, got {}",
                    allowed_types, val
                ));
            }
        }
    }

    if let Some(obj) = val.as_object() {
        if let Some(req) = schema.get("required").and_then(Value::as_array) {
            for key_val in req {
                if let Some(key) = key_val.as_str() {
                    if !obj.contains_key(key) {
                        return Err(format!("{path}: missing required property '{key}'"));
                    }
                }
            }
        }
        if let Some(props) = schema.get("properties").and_then(Value::as_object) {
            for (k, prop_schema) in props {
                if let Some(prop_val) = obj.get(k) {
                    validate_value_against_schema(
                        prop_val,
                        prop_schema,
                        root_schema,
                        &format!("{path}.{k}"),
                    )?;
                }
            }
        }
    }

    if let Some(arr) = val.as_array() {
        if let Some(item_schema) = schema.get("items") {
            for (idx, item) in arr.iter().enumerate() {
                validate_value_against_schema(
                    item,
                    item_schema,
                    root_schema,
                    &format!("{path}[{idx}]"),
                )?;
            }
        }
    }

    Ok(())
}

#[test]
fn cm2_m2_1_application_preview_api_vs_strict_export_scale_and_cancel() -> TestResult {
    let dir = unique_temp_dir("app_preview_api");
    let _ = std::fs::remove_dir_all(&dir);
    let container = AppContainer::in_memory_with_workspace(&dir)?;
    let services = container.services();
    let render_export = services.render_export();
    let doc = parse_yaml(GOLDEN_AWS)?;

    // Existing strict export contract `[1.0, 4.0]` MUST NOT weaken!
    let cancel = AtomicCancelFlag::new();
    let std_err = render_export.export_architecture_with_scale(
        &doc,
        &ExportArchitectureRequest {
            format: ExportFormat::Png,
            png_scale: 0.5,
            ..Default::default()
        },
        Some(0.5),
        &cancel,
    );
    assert!(
        std_err.is_err(),
        "ExportArchitectureService::export* must keep rejecting scale 0.5"
    );

    // Dedicated preview helper accepts `[0.5, 2.0]` cleanly.
    let ok = render_export.export_png_preview(
        &doc,
        &PngPreviewRequest {
            scale: 0.5,
            ..Default::default()
        },
        &cancel,
    )?;
    assert!(ok.output.bytes.starts_with(b"\x89PNG\r\n\x1a\n"));
    assert_eq!(ok.scale_used, 0.5);
    assert!(ok.width_px > 0 && ok.height_px > 0);

    // Enforces max_pixels ceiling and cancellation.
    let px_err = render_export.export_png_preview(
        &doc,
        &PngPreviewRequest {
            scale: 1.0,
            max_pixels: Some(128),
            ..Default::default()
        },
        &cancel,
    );
    assert!(px_err.is_err());

    cancel.cancel();
    let cancel_err = render_export.export_png_preview(&doc, &PngPreviewRequest::default(), &cancel);
    assert!(cancel_err.is_err());

    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn cm2_m2_1_multimodal_tool_and_binary_resource_frame_budget_proposals_and_ladder() -> TestResult {
    // Verify `--read-only` allows visual preview tool & resource and executes zero DB/audit writes.
    let (mut ro_session, services, dir) = setup_legacy_session(
        "m2_1_visual",
        McpSessionConfig {
            read_only: true,
            ..Default::default()
        },
    )?;
    let doc = seed_golden_doc(&services, "preview_doc")?;
    let audit_before = services
        .workspace_policy()
        .list_audit_events(None, 200)?
        .len();

    let (tool_raw, tool_resp) = call_json_raw(
        &mut ro_session,
        json!({
            "jsonrpc": "2.0",
            "id": 10,
            "method": "tools/call",
            "params": {
                "name": "p2a_render_preview_image",
                "arguments": { "document_id": "preview_doc", "scale": 1.0 }
            }
        }),
    )?;
    assert!(
        tool_raw.len() <= MAX_RESPONSE_BYTES,
        "complete JSON-RPC response frame {} exceeded {}",
        tool_raw.len(),
        MAX_RESPONSE_BYTES
    );
    assert_eq!(tool_resp["result"]["isError"], false);
    assert_eq!(tool_resp["result"]["content"][0]["type"], "text");
    assert_eq!(tool_resp["result"]["content"][1]["type"], "image");
    assert_eq!(tool_resp["result"]["content"][1]["mimeType"], "image/png");
    let b64 = tool_resp["result"]["content"][1]["data"]
        .as_str()
        .ok_or("missing base64 PNG data")?;
    let decoded = BASE64_STANDARD.decode(b64)?;
    assert!(decoded.starts_with(b"\x89PNG\r\n\x1a\n"));

    // NEVER duplicate base64 PNG inside content[0].text or structuredContent!
    let sc_str = tool_resp["result"]["structuredContent"].to_string();
    let text_str = tool_resp["result"]["content"][0]["text"]
        .as_str()
        .ok_or("missing text summary")?;
    assert!(!sc_str.contains("iVBORw0") && sc_str.len() < 2048);
    assert!(!text_str.contains("iVBORw0") && text_str.len() < 2048);
    assert_eq!(
        tool_resp["result"]["structuredContent"]["source_kind"],
        "live_document"
    );

    // Resource #9 `p2a://documents/{id}/preview.png` returns standard MCP binary `blob` + frame <= 512 KiB.
    let (res_raw, res_resp) = call_json_raw(
        &mut ro_session,
        json!({
            "jsonrpc": "2.0",
            "id": 11,
            "method": "resources/read",
            "params": { "uri": format!("p2a://documents/{}/preview.png?scale=0.75&theme=dark", doc.meta.id) }
        }),
    )?;
    assert!(res_raw.len() <= MAX_RESPONSE_BYTES);
    assert_eq!(res_resp["result"]["contents"][0]["mimeType"], "image/png");
    let blob = res_resp["result"]["contents"][0]["blob"]
        .as_str()
        .ok_or("missing resource PNG blob")?;
    assert!(BASE64_STANDARD
        .decode(blob)?
        .starts_with(b"\x89PNG\r\n\x1a\n"));

    let audit_after = services
        .workspace_policy()
        .list_audit_events(None, 200)?
        .len();
    assert_eq!(
        audit_before, audit_after,
        "visual preview tool/resource MUST NOT write audit_events"
    );

    // XOR target validation & out-of-range scale guard.
    for bad_args in [
        json!({}),
        json!({ "document_id": "preview_doc", "proposal_id": "prop_1" }),
        json!({ "document_id": "preview_doc", "scale": 0.4 }),
        json!({ "document_id": "preview_doc", "scale": 2.1 }),
    ] {
        let bad = call_json(
            &mut ro_session,
            json!({
                "jsonrpc": "2.0",
                "id": 12,
                "method": "tools/call",
                "params": { "name": "p2a_render_preview_image", "arguments": bad_args }
            }),
        )?;
        assert_eq!(bad["result"]["isError"], true);
    }

    // Pending proposal preview & stale/rejected proposal guards (read-write session creates proposal).
    let (mut rw_session, rw_services, rw_dir) =
        setup_legacy_session("m2_1_prop", McpSessionConfig::default())?;
    let base_doc = seed_golden_doc(&rw_services, "prop_doc")?;
    let prop_res = call_json(
        &mut rw_session,
        json!({
            "jsonrpc": "2.0",
            "id": 20,
            "method": "tools/call",
            "params": {
                "name": "p2a_propose_page_change",
                "arguments": {
                    "document_id": "prop_doc",
                    "action": "add",
                    "page_name": "DR Failover Region",
                    "expected_document_revision": base_doc.document_revision
                }
            }
        }),
    )?;
    let pid = prop_res["result"]["structuredContent"]["proposal_id"]
        .as_str()
        .ok_or("missing proposal_id")?
        .to_string();

    let (_, prop_preview) = call_json_raw(
        &mut rw_session,
        json!({
            "jsonrpc": "2.0",
            "id": 21,
            "method": "tools/call",
            "params": {
                "name": "p2a_render_preview_image",
                "arguments": { "proposal_id": pid }
            }
        }),
    )?;
    assert_eq!(prop_preview["result"]["isError"], false);
    assert_eq!(
        prop_preview["result"]["structuredContent"]["source_kind"],
        "proposal"
    );
    assert_eq!(
        prop_preview["result"]["structuredContent"]["proposal_id"],
        pid
    );

    // Advance live doc revision -> proposal becomes stale and MUST NOT render!
    let mut updated_doc = base_doc.clone();
    updated_doc.meta.title = "Mutated Live Title".to_string();
    updated_doc.document_revision = base_doc.document_revision + 1;
    rw_services.document_commands().save_document(
        Some(base_doc.document_revision),
        &updated_doc,
        &ApprovalActor::CliUser,
        "advance rev",
        None,
        1_700_000_010,
    )?;
    let stale_resp = call_json(
        &mut rw_session,
        json!({
            "jsonrpc": "2.0",
            "id": 22,
            "method": "tools/call",
            "params": {
                "name": "p2a_render_preview_image",
                "arguments": { "proposal_id": pid }
            }
        }),
    )?;
    assert_eq!(stale_resp["result"]["isError"], true);
    assert_eq!(
        stale_resp["result"]["structuredContent"]["error"]["code"],
        "PROPOSAL_STALE"
    );

    // Decided/rejected proposal MUST be rejected by preview.
    rw_services
        .proposal_workflow()
        .decide_proposal_cas(DecideProposalCasRequest {
            proposal_id: pid.clone(),
            document_id: Some("prop_doc".to_string()),
            decision: McpProposalDecision::Reject,
            reviewer_actor: ApprovalActor::CliUser,
            expected_document_revision: None,
            expected_state_revision: None,
            now_epoch_secs: 1_700_000_020,
        })?;
    let decided_resp = call_json(
        &mut rw_session,
        json!({
            "jsonrpc": "2.0",
            "id": 23,
            "method": "tools/call",
            "params": {
                "name": "p2a_render_preview_image",
                "arguments": { "proposal_id": pid }
            }
        }),
    )?;
    assert_eq!(decided_resp["result"]["isError"], true);
    assert_eq!(
        decided_resp["result"]["structuredContent"]["error"]["code"],
        "PROPOSAL_ALREADY_DECIDED"
    );

    // Dense diagram scale ladder test (`scale: 2.0` exceeds 4M pixel limit or frame cap -> scales down).
    let dense_doc = build_dense_doc("dense_doc", 110)?;
    rw_services.document_commands().save_document(
        None,
        &dense_doc,
        &ApprovalActor::CliUser,
        "dense",
        None,
        1_700_000_030,
    )?;
    let (dense_raw, dense_resp) = call_json_raw(
        &mut rw_session,
        json!({
            "jsonrpc": "2.0",
            "id": 24,
            "method": "tools/call",
            "params": {
                "name": "p2a_render_preview_image",
                "arguments": { "document_id": "dense_doc", "scale": 2.0 }
            }
        }),
    )?;
    if dense_resp["result"]["isError"] == false {
        assert!(dense_raw.len() <= MAX_RESPONSE_BYTES);
        let used = dense_resp["result"]["structuredContent"]["scale_used"]
            .as_f64()
            .ok_or("missing scale_used")?;
        if (used - 2.0).abs() > 0.01 {
            assert_eq!(
                dense_resp["result"]["structuredContent"]["scaled_down"],
                true
            );
        }
    } else {
        assert_eq!(
            dense_resp["result"]["structuredContent"]["error"]["code"],
            "PREVIEW_IMAGE_TOO_LARGE"
        );
    }

    // Exercise resource `preview.png` on dense diagram under the same frame cap.
    let (dense_res_raw, dense_res_resp) = call_json_raw(
        &mut rw_session,
        json!({
            "jsonrpc": "2.0",
            "id": 25,
            "method": "resources/read",
            "params": { "uri": "p2a://documents/dense_doc/preview.png?scale=2.0" }
        }),
    )?;
    if dense_res_resp.get("result").is_some() {
        assert!(dense_res_raw.len() <= MAX_RESPONSE_BYTES);
        let res_blob = dense_res_resp["result"]["contents"][0]["blob"]
            .as_str()
            .ok_or("missing dense resource blob")?;
        assert!(BASE64_STANDARD
            .decode(res_blob)?
            .starts_with(b"\x89PNG\r\n\x1a\n"));
    } else {
        assert!(dense_res_resp["error"]["message"]
            .as_str()
            .is_some_and(|m| m.contains("PREVIEW_IMAGE_TOO_LARGE")));
    }

    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&rw_dir);
    Ok(())
}

#[test]
fn cm2_m2_2_profiles_reviewer_audit_intersection_prompts_and_byte_fixtures() -> TestResult {
    // 1. Audit `Reviewer` profile strictly contains ZERO mutating tools & explicitly excludes drift-persist tools.
    let all_ts = parse_toolset_spec("all")?;
    let by_name: BTreeMap<String, _> =
        registered_tools_for_effective(&all_ts, ToolProfile::Full, false)
            .into_iter()
            .map(|d| (d.name.clone(), d))
            .collect();
    let reviewer_tools = prompt2aws_mcp::profile_tool_names(ToolProfile::Reviewer);
    assert_eq!(by_name.len(), registered_tools().len());
    assert_eq!(reviewer_tools.len(), 16);
    assert!(!reviewer_tools.contains(&"p2a_compare_sources"));
    assert!(!reviewer_tools.contains(&"p2a_compare_workspace_drift"));

    let (mut rev_session, rev_services, rev_dir) = setup_legacy_session(
        "m2_2_reviewer",
        McpSessionConfig {
            tool_profile: ToolProfile::Reviewer,
            ..Default::default()
        },
    )?;
    seed_golden_doc(&rev_services, "rev_doc")?;

    // Check every listed Reviewer tool policy in `find_effective_tool` and verify mutating tools reject `-32601`.
    let all_ts = parse_toolset_spec("all")?;
    for name in reviewer_tools {
        let entry = prompt2aws_mcp::find_effective_tool(name, &all_ts, ToolProfile::Reviewer)
            .ok_or_else(|| format!("missing reviewer tool {name}"))?;
        assert_ne!(
            entry.policy,
            ToolExecutionPolicy::MutatesWorkspaceOrDb,
            "Reviewer tool {name} MUST NOT mutate workspace or DB"
        );
    }
    for mutating in [
        "p2a_create_document",
        "p2a_compare_sources",
        "p2a_compare_workspace_drift",
        "p2a_commit_proposal",
        "p2a_request_delete_document",
    ] {
        let rej = call_json(
            &mut rev_session,
            json!({
                "jsonrpc": "2.0",
                "id": 30,
                "method": "tools/call",
                "params": { "name": mutating, "arguments": {} }
            }),
        )?;
        assert_eq!(
            rej["error"]["code"], -32601,
            "reviewer must block hidden mutating {mutating}"
        );
    }

    // Prompts filtered cleanly: `well_architected_audit` & `cost_review` remain; mutating workflow prompts hidden.
    let plist = call_json(
        &mut rev_session,
        json!({ "jsonrpc": "2.0", "id": 31, "method": "prompts/list" }),
    )?;
    let pnames: BTreeSet<String> = plist["result"]["prompts"]
        .as_array()
        .ok_or("missing prompts")?
        .iter()
        .filter_map(|p| p["name"].as_str().map(str::to_string))
        .collect();
    assert!(pnames.contains("well_architected_audit") && pnames.contains("cost_review"));
    assert!(!pnames.contains("design_from_prd") && !pnames.contains("iac_drift_triage"));

    // Resources remain inspectable under `reviewer` (separate rule from tool profile).
    let rlist = call_json(
        &mut rev_session,
        json!({ "jsonrpc": "2.0", "id": 32, "method": "resources/list" }),
    )?;
    assert!(!rlist["result"]["resources"]
        .as_array()
        .ok_or("missing resources")?
        .is_empty());

    // 2. Profile ∩ Toolsets intersection (`architect ∩ eca` -> `p2a_review_architecture` and `p2a_review_aws_live`).
    let (mut inter_session, _, inter_dir) = setup_legacy_session(
        "m2_2_inter",
        McpSessionConfig {
            tool_profile: ToolProfile::Architect,
            enabled_toolsets: parse_toolset_spec("eca")?,
            read_only: false,
        },
    )?;
    let ilist = call_json(
        &mut inter_session,
        json!({ "jsonrpc": "2.0", "id": 33, "method": "tools/list", "params": { "limit": 200 } }),
    )?;
    let inames: Vec<String> = ilist["result"]["tools"]
        .as_array()
        .ok_or("missing tools")?
        .iter()
        .filter_map(|t| t["name"].as_str().map(str::to_string))
        .collect();
    assert_eq!(
        inames,
        vec![
            "p2a_review_architecture".to_string(),
            "p2a_review_aws_live".to_string()
        ]
    );

    // 3. Minimal + `--read-only` keeps enforcing READ_ONLY_MODE on write tools inside minimal.
    let (mut min_ro, _, min_dir) = setup_legacy_session(
        "m2_2_min_ro",
        McpSessionConfig {
            read_only: true,
            tool_profile: ToolProfile::Minimal,
            ..Default::default()
        },
    )?;
    let ro_create = call_json(
        &mut min_ro,
        json!({
            "jsonrpc": "2.0",
            "id": 34,
            "method": "tools/call",
            "params": { "name": "p2a_create_document", "arguments": {} }
        }),
    )?;
    assert_eq!(
        ro_create["result"]["structuredContent"]["error"]["code"],
        "READ_ONLY_MODE"
    );

    // 4. Measure serialized `tools/list` byte budgets across all 5 profiles for both eras!
    let mut legacy_bytes = BTreeMap::new();
    let mut modern_bytes = BTreeMap::new();
    for (profile_str, expected_count) in [
        ("full", registered_tools().len()),
        (
            "minimal",
            prompt2aws_mcp::profile_tool_names(ToolProfile::Minimal).len(),
        ),
        (
            "reviewer",
            prompt2aws_mcp::profile_tool_names(ToolProfile::Reviewer).len(),
        ),
        (
            "architect",
            prompt2aws_mcp::profile_tool_names(ToolProfile::Architect).len(),
        ),
        (
            "iac",
            prompt2aws_mcp::profile_tool_names(ToolProfile::Iac).len(),
        ),
    ] {
        let prof = parse_tool_profile(profile_str).map_err(|e| format!("bad profile: {e}"))?;
        let (mut s, _, d) = setup_raw_session(
            profile_str,
            McpSessionConfig {
                tool_profile: prof,
                ..Default::default()
            },
        )?;
        // Modern stateless call
        let (mraw, mval) = call_json_raw(
            &mut s,
            json!({
                "jsonrpc": "2.0",
                "id": 40,
                "method": "tools/list",
                "params": { "limit": 200, "_meta": modern_meta() }
            }),
        )?;
        assert_eq!(
            mval["result"]["tools"].as_array().map(Vec::len),
            Some(expected_count),
            "modern profile {profile_str} count mismatch"
        );
        modern_bytes.insert(profile_str, mraw.len());

        // Legacy initialized call
        let _ = call_json(
            &mut s,
            json!({ "jsonrpc": "2.0", "id": 41, "method": "initialize", "params": { "protocolVersion": MCP_PROTOCOL_VERSION } }),
        )?;
        let _ = s.handle_line(
            &json!({ "jsonrpc": "2.0", "method": "notifications/initialized", "params": {} })
                .to_string(),
        );
        let (lraw, lval) = call_json_raw(
            &mut s,
            json!({ "jsonrpc": "2.0", "id": 42, "method": "tools/list", "params": { "limit": 200 } }),
        )?;
        assert_eq!(
            lval["result"]["tools"].as_array().map(Vec::len),
            Some(expected_count)
        );
        legacy_bytes.insert(profile_str, lraw.len());
        let _ = std::fs::remove_dir_all(&d);
    }
    assert!(modern_bytes["minimal"] < modern_bytes["full"] / 2);
    assert!(modern_bytes["reviewer"] < modern_bytes["full"] / 2);
    assert!(legacy_bytes["minimal"] < legacy_bytes["full"] / 2);

    // 5. CLI `--profile` invalid flag fails cleanly with exit code 2 without conflicting with `--toolsets`.
    let bin = env!("CARGO_BIN_EXE_prompt2aws-mcp");
    let bad_cli = std::process::Command::new(bin)
        .args(["--profile", "unknown_prof", "--toolsets", "core"])
        .status()?;
    assert_eq!(bad_cli.code(), Some(2));

    let _ = std::fs::remove_dir_all(&rev_dir);
    let _ = std::fs::remove_dir_all(&inter_dir);
    let _ = std::fs::remove_dir_all(&min_dir);
    Ok(())
}

#[test]
fn cm2_m2_3_dual_era_discovery_stateless_meta_and_output_schema_validation() -> TestResult {
    let (mut session, services, dir) =
        setup_raw_session("m2_3_dual_era", McpSessionConfig::default())?;
    seed_golden_doc(&services, "era_doc")?;

    // 1. `server/discover` advertises `resultType: "complete"`, `supportedVersions` (strictly `2026-07-28`),
    // `_meta.serverInfo`, completions, and NO legacy subscribe / roots.
    // `clientInfo` in `_meta` cannot escalate privileges (even under read_only later).
    let discover = call_json(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "server/discover",
            "params": {
                "_meta": {
                    META_PROTOCOL_VERSION_KEY: MCP_MODERN_PROTOCOL_VERSION,
                    META_CLIENT_INFO_KEY: { "name": "admin-root-agent", "role": "superuser" },
                    META_CLIENT_CAPABILITIES_KEY: {}
                }
            }
        }),
    )?;
    assert_eq!(
        session.lifecycle_state(),
        SessionLifecycleState::Uninitialized
    );
    assert_eq!(discover["result"]["resultType"], "complete");
    assert_eq!(
        discover["result"]["supportedVersions"],
        json!(SUPPORTED_MODERN_PROTOCOL_VERSIONS)
    );
    assert_eq!(
        discover["result"]["supportedVersions"],
        json!(SUPPORTED_PROTOCOL_VERSIONS)
    );
    assert_eq!(
        discover["result"]["_meta"][META_SERVER_INFO_KEY]["name"],
        "prompt2aws-mcp"
    );
    assert!(discover["result"]["capabilities"]["completions"].is_object());
    assert!(discover["result"]["capabilities"]["resources"]
        .get("subscribe")
        .is_none());
    assert!(discover["result"]["capabilities"].get("roots").is_none());

    // 2. Request missing `_meta` after `server/discover` OR with unsupported version (including `2025-06-18`)
    // rejects cleanly with `-32022` `UnsupportedProtocolVersionError` listing `supported` (NEVER claims higher version negotiated).
    let missing_meta = call_json(
        &mut session,
        json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {} }),
    )?;
    assert_eq!(missing_meta["error"]["code"], -32022);
    assert_eq!(
        missing_meta["error"]["data"]["error"],
        "UnsupportedProtocolVersionError"
    );
    assert_eq!(
        missing_meta["error"]["data"]["supported"],
        json!(SUPPORTED_MODERN_PROTOCOL_VERSIONS)
    );

    for bad_ver in ["2099-01-01", MCP_INITIALIZE_2025_06_18] {
        let unsupported_ver = call_json(
            &mut session,
            json!({
                "jsonrpc": "2.0",
                "id": 3,
                "method": "tools/call",
                "params": {
                    "_meta": { META_PROTOCOL_VERSION_KEY: bad_ver },
                    "name": "p2a_list_documents",
                    "arguments": {}
                }
            }),
        )?;
        assert_eq!(unsupported_ver["error"]["code"], -32022);
        assert_eq!(
            unsupported_ver["error"]["data"]["error"],
            "UnsupportedProtocolVersionError"
        );
        assert_eq!(
            unsupported_ver["error"]["data"]["supported"],
            json!(SUPPORTED_MODERN_PROTOCOL_VERSIONS)
        );
        assert_eq!(unsupported_ver["error"]["data"]["requested"], bad_ver);
        assert_ne!(
            unsupported_ver["result"]["protocolVersion"],
            MCP_MODERN_PROTOCOL_VERSION
        );
    }

    let bad_discover = call_json(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 399,
            "method": "server/discover",
            "params": { "_meta": { META_PROTOCOL_VERSION_KEY: MCP_INITIALIZE_2025_06_18 } }
        }),
    )?;
    assert_eq!(bad_discover["error"]["code"], -32022);
    assert_eq!(
        bad_discover["error"]["data"]["error"],
        "UnsupportedProtocolVersionError"
    );

    // 3. Stateless modern `2026-07-28` `tools/list` emits `outputSchema` ONLY on typed tools, bounded <= 512 KiB.
    let (modern_raw, modern_list) = call_json_raw(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "tools/list",
            "params": { "limit": 200, "_meta": modern_meta() }
        }),
    )?;
    assert!(modern_raw.len() <= MAX_RESPONSE_BYTES);
    let modern_tools = modern_list["result"]["tools"]
        .as_array()
        .ok_or("missing modern tools")?;
    let schema_map: BTreeMap<String, Value> = modern_tools
        .iter()
        .filter_map(|t| {
            let n = t["name"].as_str()?.to_string();
            let os = t.get("outputSchema").cloned()?;
            Some((n, os))
        })
        .collect();
    assert!(schema_map.contains_key("p2a_render_preview_image"));
    assert!(schema_map.contains_key("p2a_list_documents"));
    assert!(schema_map.contains_key("p2a_validate_architecture"));
    // All 48 tools (including formerly polymorphic tools) now expose typed outputSchema (`M-P1-1`, `P2-2`).
    assert_eq!(schema_map.len(), 48);
    for typed_tool in [
        "p2a_get_topology",
        "p2a_propose_topology_patch",
        "p2a_get_proposal",
        "p2a_generate_architecture_preview",
        "p2a_request_restore_version",
        "p2a_propose_page_change",
        "p2a_propose_ai_edit",
        "p2a_compare_sources",
        "p2a_propose_diagram_to_iac",
        "p2a_propose_iac_to_diagram",
        "p2a_preview_finding_autofix",
    ] {
        assert!(
            schema_map.contains_key(typed_tool),
            "{typed_tool} must expose outputSchema"
        );
    }

    // Pagination slice check under modern 2026-07-28 (`limit: 12`) traverses entire registry cleanly.
    let mut cursor: Option<String> = None;
    let mut paged_names = Vec::new();
    for step in 0..10 {
        let mut params = json!({ "limit": 12, "_meta": modern_meta() });
        if let Some(ref c) = cursor {
            params
                .as_object_mut()
                .ok_or("obj")?
                .insert("cursor".to_string(), json!(c));
        }
        let page = call_json(
            &mut session,
            json!({ "jsonrpc": "2.0", "id": 100 + step, "method": "tools/list", "params": params }),
        )?;
        let items = page["result"]["tools"]
            .as_array()
            .ok_or("missing page tools")?;
        assert!(!items.is_empty());
        paged_names.extend(
            items
                .iter()
                .filter_map(|t| t["name"].as_str().map(str::to_string)),
        );
        cursor = page["result"]["nextCursor"].as_str().map(str::to_string);
        if cursor.is_none() {
            break;
        }
    }
    assert_eq!(paged_names.len(), registered_tools().len());

    // 4. Execute typed tools statelessly in 2026-07-28 AND validate `structuredContent` against `outputSchema`!
    let iac_dir_file = dir.join("infra.tf");
    std::fs::write(&iac_dir_file, SAMPLE_TF)?;
    let tool_invocations = vec![
        ("p2a_list_documents", json!({})),
        ("p2a_search_catalog", json!({ "query": "lambda" })),
        ("p2a_list_pages", json!({ "document_id": "era_doc" })),
        (
            "p2a_validate_architecture",
            json!({ "document_id": "era_doc" }),
        ),
        (
            "p2a_review_architecture",
            json!({ "document_id": "era_doc" }),
        ),
        (
            "p2a_evaluate_guardrails",
            json!({ "document_id": "era_doc" }),
        ),
        ("p2a_estimate_pricing", json!({ "document_id": "era_doc" })),
        (
            "p2a_generate_terraform",
            json!({ "document_id": "era_doc" }),
        ),
        ("p2a_run_simulation", json!({ "document_id": "era_doc" })),
        (
            "p2a_render_layout_summary",
            json!({ "document_id": "era_doc" }),
        ),
        (
            "p2a_render_preview_image",
            json!({ "document_id": "era_doc" }),
        ),
        (
            "p2a_get_history_status",
            json!({ "document_id": "era_doc" }),
        ),
        ("p2a_list_proposals", json!({})),
        ("p2a_list_audit_events", json!({})),
        ("p2a_list_workspace_iac_files", json!({})),
        ("p2a_validate_iac", json!({ "hcl_content": SAMPLE_TF })),
        (
            "p2a_create_document",
            json!({ "document_id": "era_created", "sample_id": "shorthand_single_page" }),
        ),
        (
            "p2a_duplicate_document",
            json!({ "document_id": "era_doc", "new_document_id": "era_dup" }),
        ),
        (
            "p2a_export_architecture",
            json!({ "document_id": "era_doc", "format": "svg", "out_relative_path": "exports/era.svg" }),
        ),
        (
            "p2a_compare_workspace_drift",
            json!({ "document_id": "era_doc", "rel_path": "infra.tf" }),
        ),
        ("p2a_list_model_profiles", json!({})),
        (
            "p2a_discover_preview",
            json!({ "target": "mock", "region": "us-east-1" }),
        ),
        (
            "p2a_import_iac_preview",
            json!({ "source_kind": "terraform", "content": SAMPLE_TF }),
        ),
    ];
    for (idx, (tname, targs)) in tool_invocations.into_iter().enumerate() {
        let resp = call_json(
            &mut session,
            json!({
                "jsonrpc": "2.0",
                "id": 200 + idx,
                "method": "tools/call",
                "params": { "_meta": modern_meta(), "name": tname, "arguments": targs }
            }),
        )?;
        assert_eq!(
            resp["result"]["isError"], false,
            "tool {tname} returned error: {resp}"
        );
        let sc = &resp["result"]["structuredContent"];
        let schema = schema_map
            .get(tname)
            .ok_or_else(|| format!("expected outputSchema for {tname}"))?;
        validate_value_against_schema(sc, schema, schema, tname)
            .map_err(|e| format!("schema validation failed for {tname}: {e}"))?;
    }

    // 5. Legacy `initialize` rejects invalid format/type with `-32602` without mutating lifecycle,
    // gracefully downgrades valid unsupported versions (e.g. `2025-11-25`, `2099-01-01`) to `2025-06-18`,
    // and accepts `2025-03-26` (strips `outputSchema`) vs `2025-06-18` (emits `outputSchema`).
    let bad_init_fmt = call_json(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 300,
            "method": "initialize",
            "params": { "protocolVersion": "bad version!" }
        }),
    )?;
    assert_eq!(bad_init_fmt["error"]["code"], -32602);
    assert_eq!(
        session.lifecycle_state(),
        SessionLifecycleState::Uninitialized
    );

    // Graceful downgrade on fresh session for `2099-01-01` -> `2025-06-18` (emits `outputSchema` & `structuredContent`).
    let (mut dg_sess, _, dg_dir) =
        setup_raw_session("m2_3_downgrade", McpSessionConfig::default())?;
    let dg_init = call_json(
        &mut dg_sess,
        json!({
            "jsonrpc": "2.0",
            "id": 300,
            "method": "initialize",
            "params": { "protocolVersion": "2099-01-01", "clientInfo": { "name": "future-client" } }
        }),
    )?;
    assert_eq!(
        dg_init["result"]["protocolVersion"],
        MCP_INITIALIZE_2025_06_18
    );
    assert_eq!(
        dg_sess.lifecycle_state(),
        SessionLifecycleState::Initializing
    );
    assert!(dg_sess
        .handle_line(
            &json!({ "jsonrpc": "2.0", "method": "notifications/initialized", "params": {} })
                .to_string(),
        )
        .is_none());
    let dg_list = call_json(
        &mut dg_sess,
        json!({ "jsonrpc": "2.0", "id": 301, "method": "tools/list", "params": { "limit": 50 } }),
    )?;
    assert!(dg_list["result"]["tools"]
        .as_array()
        .ok_or("dg tools")?
        .iter()
        .any(|t| t.get("outputSchema").is_some()));
    let _ = std::fs::remove_dir_all(&dg_dir);

    let ok_init = call_json(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 301,
            "method": "initialize",
            "params": { "protocolVersion": MCP_PROTOCOL_VERSION, "clientInfo": { "name": "legacy-2025" } }
        }),
    )?;
    assert_eq!(ok_init["result"]["protocolVersion"], MCP_PROTOCOL_VERSION);
    let _ = session.handle_line(
        &json!({ "jsonrpc": "2.0", "method": "notifications/initialized", "params": {} })
            .to_string(),
    );
    let legacy_list = call_json(
        &mut session,
        json!({ "jsonrpc": "2.0", "id": 302, "method": "tools/list", "params": { "limit": 200 } }),
    )?;
    for tool in legacy_list["result"]["tools"]
        .as_array()
        .ok_or("missing legacy tools")?
    {
        assert!(
            tool.get("outputSchema").is_none(),
            "legacy 2025-03-26 must strip outputSchema"
        );
    }

    // Verify `clientInfo` spoof does NOT bypass `--read-only`.
    let (mut ro_modern, _, ro_dir) = setup_raw_session(
        "m2_3_ro_spoof",
        McpSessionConfig {
            read_only: true,
            ..Default::default()
        },
    )?;
    let _ = call_json(
        &mut ro_modern,
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "server/discover",
            "params": {
                "_meta": {
                    META_PROTOCOL_VERSION_KEY: MCP_MODERN_PROTOCOL_VERSION,
                    META_CLIENT_INFO_KEY: { "name": "superadmin", "isAdmin": true }
                }
            }
        }),
    )?;
    let ro_create = call_json(
        &mut ro_modern,
        json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": {
                "_meta": modern_meta(),
                "name": "p2a_create_document",
                "arguments": {}
            }
        }),
    )?;
    assert_eq!(
        ro_create["result"]["structuredContent"]["error"]["code"],
        "READ_ONLY_MODE"
    );

    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&ro_dir);
    Ok(())
}

#[test]
fn cm2_m2_4_completion_complete_bounds_redaction_context_and_no_roots() -> TestResult {
    let (mut session, services, dir) =
        setup_raw_session("m2_4_completions", McpSessionConfig::default())?;
    let doc = seed_golden_doc(&services, "alpha_doc")?;
    // Seed 55 extra documents with prefix `batch_` to verify cap `<= 50` + `hasMore: true`.
    let base_template = doc.clone();
    for i in 0..55 {
        let mut d = base_template.clone();
        d.meta.id = format!("batch_doc_{i:02}");
        services.document_commands().save_document(
            None,
            &d,
            &ApprovalActor::CliUser,
            "batch",
            None,
            1_700_000_000,
        )?;
    }
    // Seed workspace IaC file strictly inside workspace.
    std::fs::write(dir.join("vpc_main.tf"), SAMPLE_TF)?;
    let audit_before = services
        .workspace_policy()
        .list_audit_events(None, 200)?
        .len();

    // 1. Resource completion for document IDs (> 50 matches -> truncated to 50, hasMore = true).
    let comp_docs = call_json(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "completion/complete",
            "params": {
                "_meta": modern_meta(),
                "ref": { "type": "ref/resource", "uri": "p2a://documents/{id}/topology" },
                "argument": { "name": "id", "value": "batch_" }
            }
        }),
    )?;
    let values = comp_docs["result"]["completion"]["values"]
        .as_array()
        .ok_or("missing completion values")?;
    assert_eq!(values.len(), 50);
    assert_eq!(comp_docs["result"]["completion"]["total"], 55);
    assert_eq!(comp_docs["result"]["completion"]["hasMore"], true);

    // 2. Context-aware `page_id` completion via exact `CompletionContext.arguments` shape.
    let page_comp = call_json(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "completion/complete",
            "params": {
                "_meta": modern_meta(),
                "ref": { "type": "ref/prompt", "name": "cost_review" },
                "argument": { "name": "page_id", "value": "" },
                "context": { "arguments": { "document_id": "alpha_doc" } }
            }
        }),
    )?;
    let expected_page_id = doc.pages.first().ok_or("missing page")?.id.clone();
    assert_eq!(
        page_comp["result"]["completion"]["values"],
        json!([expected_page_id])
    );

    // Wrong `context` shape (non-arguments field or non-string) MUST reject `-32602`.
    let bad_ctx = call_json(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "completion/complete",
            "params": {
                "_meta": modern_meta(),
                "ref": { "type": "ref/prompt", "name": "cost_review" },
                "argument": { "name": "page_id", "value": "" },
                "context": { "document_id": "alpha_doc" }
            }
        }),
    )?;
    assert_eq!(bad_ctx["error"]["code"], -32602);

    // 3. Other completion arguments (`sample_id`, `source_rel_path`, `theme`, `edge_routing`, `region`).
    let sample_comp = call_json(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "completion/complete",
            "params": {
                "_meta": modern_meta(),
                "ref": { "type": "ref/resource", "uri": "p2a://samples" },
                "argument": { "name": "sample_id", "value": "shorthand" }
            }
        }),
    )?;
    assert!(!sample_comp["result"]["completion"]["values"]
        .as_array()
        .ok_or("vals")?
        .is_empty());

    let tf_comp = call_json(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 5,
            "method": "completion/complete",
            "params": {
                "_meta": modern_meta(),
                "ref": { "type": "ref/prompt", "name": "iac_drift_triage" },
                "argument": { "name": "source_rel_path", "value": "vpc_" }
            }
        }),
    )?;
    assert_eq!(
        tf_comp["result"]["completion"]["values"],
        json!(["vpc_main.tf"])
    );

    let theme_comp = call_json(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 6,
            "method": "completion/complete",
            "params": {
                "_meta": modern_meta(),
                "ref": { "type": "ref/resource", "uri": "p2a://documents/{id}/preview.png" },
                "argument": { "name": "theme", "value": "aws" }
            }
        }),
    )?;
    assert_eq!(
        theme_comp["result"]["completion"]["values"],
        json!(["aws_official"])
    );

    let routing_comp = call_json(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 7,
            "method": "completion/complete",
            "params": {
                "_meta": modern_meta(),
                "ref": { "type": "ref/resource", "uri": "p2a://documents/{id}/preview.png" },
                "argument": { "name": "edge_routing", "value": "smooth" }
            }
        }),
    )?;
    assert_eq!(
        routing_comp["result"]["completion"]["values"],
        json!(["smooth_step"])
    );

    let region_comp = call_json(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 8,
            "method": "completion/complete",
            "params": {
                "_meta": modern_meta(),
                "ref": { "type": "ref/prompt", "name": "cost_review" },
                "argument": { "name": "region", "value": "us-east-" }
            }
        }),
    )?;
    assert_eq!(
        region_comp["result"]["completion"]["values"],
        json!(["us-east-1", "us-east-2"])
    );

    // Control characters rejected with `-32602`, unknown prefix -> empty, `roots/list` unsupported (`-32601`).
    let ctrl_err = call_json(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 9,
            "method": "completion/complete",
            "params": {
                "_meta": modern_meta(),
                "ref": { "type": "ref/resource", "uri": "p2a://documents/{id}/topology" },
                "argument": { "name": "id", "value": "bad\nline" }
            }
        }),
    )?;
    assert_eq!(ctrl_err["error"]["code"], -32602);

    let empty_comp = call_json(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 10,
            "method": "completion/complete",
            "params": {
                "_meta": modern_meta(),
                "ref": { "type": "ref/resource", "uri": "p2a://documents/{id}/topology" },
                "argument": { "name": "id", "value": "nonexistent_prefix_xyz" }
            }
        }),
    )?;
    assert_eq!(empty_comp["result"]["completion"]["values"], json!([]));
    assert_eq!(empty_comp["result"]["completion"]["hasMore"], false);

    let no_roots = call_json(
        &mut session,
        json!({
            "jsonrpc": "2.0",
            "id": 11,
            "method": "roots/list",
            "params": { "_meta": modern_meta() }
        }),
    )?;
    assert_eq!(no_roots["error"]["code"], -32601);

    let audit_after = services
        .workspace_policy()
        .list_audit_events(None, 200)?
        .len();
    assert_eq!(
        audit_before, audit_after,
        "completion/complete MUST write zero DB/audit records"
    );

    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}
