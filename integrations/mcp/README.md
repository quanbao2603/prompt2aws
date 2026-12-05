# prompt2aws MCP Integration Kit

Connect your local AI coding assistant or desktop client to **`prompt2aws-mcp`** over `stdio` JSON-RPC 2.0.
All diagram mutations, IaC sync proposals, and exports enforce the **Human Approval Gate** and workspace path confinement (`--workspace`).

---

## Step 1: Build `prompt2aws-mcp`

Build and install the MCP stdio server binary from the repository root:

```bash
cargo build --release -p prompt2aws-mcp
# Optional: install onto your PATH so `prompt2aws-mcp` resolves directly
cargo install --path apps/prompt2aws-mcp
```

If you prefer not to install onto `PATH`, set `"command"` in your client config to `./target/release/prompt2aws-mcp` (or `.\target\release\prompt2aws-mcp.exe` on Windows).

Supported CLI flags (`prompt2aws-mcp --help`):
- `--workspace <DIR>` — allowlisted project root for safe exports (`SVG`, `PNG`, `Draw.io`, `Mermaid`)
- `--db <PATH>` — SQLite WAL database shared safely via optimistic concurrency (CAS) with CLI and Local Web Canvas
- `--catalog <DIR>` — optional synced AWS Architecture Icons directory

---

## Step 2: Connect Your AI Client

Pick the config template matching your client, and replace `${PWD}` (or `${workspaceFolder}`) with your project root path if your client does not expand shell/workspace variables automatically.

| Client | Config Template | Target Config Location |
|---|---|---|
| **Claude Desktop** | [`claude-desktop.json`](./claude-desktop.json) | macOS: `~/Library/Application Support/Claude/claude_desktop_config.json`<br>Windows: `%APPDATA%\Claude\claude_desktop_config.json` |
| **Cursor** | [`cursor-mcp.json`](./cursor-mcp.json) | Project: `.cursor/mcp.json`<br>Global: `~/.cursor/mcp.json` |
| **Cline** | [`cline-mcp.json`](./cline-mcp.json) | VS Code Cline `cline_mcp_settings.json` (`autoApprove` kept `[]`) |
| **Antigravity** | [`antigravity-mcp.json`](./antigravity-mcp.json) | Antigravity MCP servers config (`mcp_config.json`) |

All templates launch `prompt2aws-mcp` over `stdio` with zero network exposure and zero embedded credentials.

---

## Step 3: Load the Safe Workflow Skill (`SKILL.md`)

Point your agent rules or workspace instructions to [`SKILL.md`](./SKILL.md) so the model follows the safe Executable Cloud Architecture workflow:

1. **Inspect** topology with `p2a_list_documents` and `p2a_get_topology` (strips coordinates and raw XML).
2. **Review** 6-pillar AWS Well-Architected findings, guardrails, and offline cost with `p2a_review_architecture` and `p2a_evaluate_guardrails`.
3. **Check drift** against Terraform / TFJSON / CloudFormation / CDK with `p2a_get_drift_report` or `p2a_compare_sources`.
4. **Propose only** semantic patches via `p2a_propose_topology_patch` (persists `pending_approval` in SQLite).
5. **Human Approval Gate**: Review and approve pending proposals in Local Web Canvas or CLI before `p2a_commit_proposal` can commit.
