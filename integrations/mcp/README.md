# prompt2aws MCP Integration Kit

Connect your local AI coding assistant or desktop client to **`prompt2aws-mcp`** over `stdio` JSON-RPC 2.0 (**MCP `2025-03-26`**).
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
- `--db <PATH>` — SQLite WAL database (`${PWD}/.prompt2aws/prompt2aws.sqlite`) shared via CAS with CLI, Web Canvas, and Desktop
- `--catalog <DIR>` — optional synced AWS Architecture Icons directory
- `--read-only` — blocks mutating tools (`ToolExecutionPolicy::MutatesWorkspaceOrDb`) pre-dispatch while keeping read/compute/ask tools enabled
- `--toolsets <all|comma-list>` — filters both `tools/list` and `tools/call` (`core,workbench,eca,ai,lifecycle`; unknown toolset exits with code `2`)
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
| **Antigravity** | [`antigravity-mcp.json`](./antigravity-mcp.json) | Antigravity MCP servers config (`mcp_config.json`) | Schema aligned to MCP `2025-03-26` stdio |

> **Verification Note:** Automated end-to-end verification covers the `prompt2aws-mcp` stdio binary via `tests/stdio_e2e_tests.rs` (including the `cline-compat` protocol replay fixture). Native host UI launches (Claude Desktop / Cursor / Antigravity) depend on local client installation and should be smoke-checked manually per target client version.

---

## Step 3: Protocol Capabilities & Output Contract (`x-p2a-result-version: 2`)

- **Protocol Version:** `2025-03-26` (`tools`, `resources` + `resources/templates/list`, `prompts`, `logging/setLevel` across `debug..emergency`).
- **38 Tools across 5 Toolsets:** `core`, `lifecycle`, `ai`, `workbench`, `eca`.
- **Error Separation (`v2`):** JSON-RPC transport errors (`-32700/-32600/-32601/-32602/-32603`) return top-level `error`. Tool execution failures return `result` with `"isError": true`, `"x-p2a-result-version": 2`, text `content`, and `"structuredContent": { "x-p2a-result-version": 2, "error": { "code", "message", "retryable", "legacy_rpc_code" } }`.
- **10 Resource URI Shapes (Zero-Mutation):**
  - Static: `p2a://catalog/summary`, `p2a://samples`, `p2a://models`
  - Templates: `p2a://documents/{id}/{topology,validation,pages,review,pricing,versions}`, `p2a://proposals/{id}`
- **5 Advisory Prompts:** `design_from_prd`, `well_architected_audit`, `guardrail_remediation`, `iac_drift_triage`, `cost_review`.

---

## Step 4: Load the Safe Workflow Skill (`SKILL.md`)

Point your agent instructions to [`SKILL.md`](./SKILL.md) so the model uses paginated reads (`p2a_get_topology` with `section`/`cursor`), inspects proposals (`p2a_list_proposals` / `p2a_get_proposal`) without re-invoking AI, and respects the **Human Approval Gate** before committing or applying any changes.
