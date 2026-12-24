# prompt2aws MCP Integration Kit

Connect your local AI coding assistant or IDE client to **`prompt2aws-mcp`** over `stdio` JSON-RPC 2.0 or opt-in Streamable HTTP `/mcp` (**MCP `2025-03-26` / `2025-06-18` / `2026-07-28`**).
All diagram mutations, IaC sync proposals, and exports enforce the **Human Approval Gate**, optimistic concurrency (`CAS`), and workspace path confinement (`--workspace`).

---

## Step 1: Build `prompt2aws-mcp`

Build and install the MCP stdio server binary from the repository root:

```bash
cargo build --release -p prompt2aws-mcp
# Optional: install onto your PATH so `prompt2aws-mcp` resolves directly
cargo install --path apps/prompt2aws-mcp
```

If you prefer not to install onto `PATH`, set `"command"` in your client config to `./target/release/prompt2aws-mcp` (or `.\target\release\prompt2aws-mcp.exe` on Windows).

### Verified CLI Flags (`prompt2aws-mcp --help`)
- `--workspace <DIR>` — allowlisted project root for workspace IaC reads and exports
- `--db <PATH>` — SQLite WAL database (`${PWD}/.prompt2aws/prompt2aws.sqlite`, migration `v9`) shared via CAS with CLI and Local Web Canvas
- `--catalog <DIR>` — optional synced AWS Architecture Icons directory
- `--profile <full|minimal|reviewer|architect|iac>` — scoped toolset/read-only preset
- `--enable-mcp-apps` — advertise interactive MCP Apps UI resources (`p2a://ui/...`)
- `--read-only` — blocks mutating tools (`ToolExecutionPolicy::MutatesWorkspaceOrDb`) pre-dispatch while keeping read/compute/ask tools enabled
- `--toolsets <all|comma-list>` — filters `tools/list`, `tools/call`, resources, and prompts (`core,lifecycle,ai,workbench,eca`; unknown toolset exits with code `2`)
- `--max-active <1..=16>` — bounded concurrent worker semaphore (default `4`)
- `--deadline-secs <5..=600>` — per-request worker timeout (default `120`)

---

## Step 2: Connect Your AI Client

Pick the config template matching your client, and replace `${PWD}` (or `${workspaceFolder}`) with your project root path if your client does not expand variables automatically.

| Client | Config Template | Target Config Location | Protocol Compatibility Note |
|---|---|---|---|
| **Claude Desktop** | [`claude-desktop.json`](./claude-desktop.json) | macOS: `~/Library/Application Support/Claude/claude_desktop_config.json`<br>Windows: `%APPDATA%\Claude\claude_desktop_config.json` | Schema aligned to MCP `2025-03-26` stdio |
| **Cursor** | [`cursor-mcp.json`](./cursor-mcp.json) | Project: `.cursor/mcp.json`<br>Global: `~/.cursor/mcp.json` | Schema aligned to MCP `2025-03-26` stdio |
| **Cline** | [`cline-mcp.json`](./cline-mcp.json) | VS Code Cline `cline_mcp_settings.json` (`autoApprove` kept `[]`) | Verified in `fixtures/mcp/protocol-replay.jsonl` + `stdio_e2e_tests` |
| **Claude Code** | `prompt2aws mcp-config --client claude-code` | Project: `.mcp.json` / Global: `~/.claude.json` | Schema aligned to MCP `2025-03-26` stdio |
| **VS Code** | `prompt2aws mcp-config --client vscode` | Project: `.vscode/mcp.json` | Schema aligned to MCP `2025-03-26` stdio |
| **Antigravity** | [`antigravity-mcp.json`](./antigravity-mcp.json) | Antigravity MCP servers config (`mcp_config.json`) | Schema aligned to MCP `2025-03-26` stdio |

> **Verification Note:** Automated end-to-end verification covers the `prompt2aws-mcp` stdio binary via `tests/stdio_e2e_tests.rs`, `tests/edge_description_dqa1_tests.rs`, `tests/cross_process_parity_tests.rs`, and `fixtures/mcp/protocol-replay.jsonl`. Native host UI launches (Claude Desktop / Cursor / Antigravity) depend on local client installation and should be smoke-checked manually per target client version.

---

## Step 3: Protocol Capabilities & Output Contract (`x-p2a-result-version: 2`)

- **Protocol Version:** `2025-03-26` / `2025-06-18` / `2026-07-28` (`tools`, `resources` + `resources/templates/list`, `prompts`, `logging/setLevel` across `debug..emergency`, JSON-RPC batches up to 16 items, plus opt-in Streamable HTTP `POST /mcp` on `prompt2aws-server --enable-mcp-http`).
- **Additive Capability Advertisement (`initialize`):** Returns `capabilities.experimental.edge_description: true` and `capabilities.experimental.max_edge_description_bytes: 16384` alongside `x-p2a-schema-version: 1` (backward-compatible additive Q2 contract: `schema_version = 1`, `spec_revision = "1.2"`, `patch_version = 1`, DB `v9`). Peers should check this capability before emitting `Edge.description` mutations.
- **48 Tools across 5 Toolsets (`apps/prompt2aws-mcp/src/tools/`):**
  - `core` (16): `p2a_list_documents`, `p2a_get_topology`, `p2a_search_catalog`, `p2a_validate_architecture`, `p2a_propose_topology_patch`, `p2a_generate_architecture_preview`, `p2a_commit_proposal`, `p2a_export_architecture`, `p2a_list_versions`, `p2a_request_restore_version`, `p2a_list_pages`, `p2a_diff_version`, `p2a_duplicate_document`, `p2a_get_history_status`, `p2a_propose_page_change`, `p2a_render_preview_image` *(note: `p2a_generate_architecture_preview` belongs to both `core` and `ai` toolsets)*.
  - `lifecycle` (4): `p2a_list_proposals`, `p2a_get_proposal`, `p2a_request_delete_document`, `p2a_list_audit_events`.
  - `ai` (4): `p2a_ask_architecture`, `p2a_propose_ai_edit`, `p2a_list_model_profiles`, `p2a_distill_spec` *(plus shared `p2a_generate_architecture_preview`)*.
  - `workbench` (11): `p2a_create_document`, `p2a_generate_terraform`, `p2a_estimate_pricing`, `p2a_run_simulation`, `p2a_discover_preview`, `p2a_render_layout_summary`, `p2a_import_document_preview`, `p2a_import_drawio_preview`, `p2a_import_mermaid_preview`, `p2a_generate_spec`, `p2a_ministack_sandbox`.
  - `eca` (13): `p2a_review_architecture`, `p2a_review_aws_live`, `p2a_evaluate_guardrails`, `p2a_validate_iac`, `p2a_import_iac_preview`, `p2a_import_cloudformation_preview`, `p2a_compare_sources`, `p2a_propose_diagram_to_iac`, `p2a_propose_iac_to_diagram`, `p2a_get_drift_report`, `p2a_preview_finding_autofix`, `p2a_list_workspace_iac_files`, `p2a_compare_workspace_drift`.
- **Bounded & Redacted `Edge.description` + `NormalizationReport`:**
  - `p2a_get_topology`, `p2a_get_proposal`, and `p2a_propose_topology_patch` round-trip optional `Edge.description` (omitted preserves, string sets, `null` clears via `update_edge`), automatically redacted by `Redactor` (`sanitize_mcp_value`), bounded to `16 KiB` per edge (`1 MiB` per document), and paginated under the `256 KiB` preview target / `512 KiB` hard JSON-RPC frame cap.
  - AI previews (`p2a_generate_architecture_preview`, `p2a_propose_ai_edit`) run conservative hygiene (`p2a-hygiene/1`) and attach a bounded, redacted `NormalizationReport` onto `McpProposalPreviewBundle` (`normalization_report`) for human reviewers in Local Web Canvas and CLI `proposals show` prior to approval, while `p2a_get_proposal` inspects the post-hygiene candidate (`proposed_doc` / `preview.proposed_document`) without re-invoking AI.
- **Error Separation (`v2`):** JSON-RPC transport errors (`-32700/-32600/-32601/-32602/-32603`) return top-level `error`. Tool execution failures return `result` with `"isError": true`, `"x-p2a-result-version": 2`, text `content`, and `"structuredContent": { "x-p2a-result-version": 2, "error": { "code", "message", "retryable", "legacy_rpc_code" } }`.
- **10 Resource URI Shapes (Zero-Mutation):**
  - Static (3): `p2a://catalog/summary`, `p2a://samples`, `p2a://models`
  - Templates (7): `p2a://documents/{id}/{topology,validation,pages,review,pricing,versions}`, `p2a://proposals/{id}`
- **5 Advisory Prompts:** `design_from_prd`, `well_architected_audit`, `guardrail_remediation`, `iac_drift_triage`, `cost_review`.

---

## Step 4: Load the Safe Workflow Skill (`SKILL.md`)

Point your agent instructions to [`SKILL.md`](./SKILL.md) so the model checks `capabilities.experimental.edge_description` on `initialize`, uses paginated reads (`p2a_get_topology` with `section`/`cursor`), inspects proposals (`p2a_list_proposals` / `p2a_get_proposal`) without re-invoking AI, and respects the **Human Approval Gate** before committing or applying any changes.
