# `prompt2aws-mcp` Quickstart Guide

Connect **Claude Desktop**, **Claude Code**, **VS Code**, **Cursor**, **Windsurf**, **Antigravity**, or **Cline** to `prompt2aws-mcp` over `stdio` JSON-RPC 2.0 or opt-in Streamable HTTP `/mcp` (**MCP `2025-03-26` / `2025-06-18` / `2026-07-28`**, `44` tools across `5` toolsets, SQLite WAL `v8`).

> **Safety & Human Approval Gate:** `prompt2aws-mcp` shares the workspace SQLite WAL database with `prompt2aws` CLI and `prompt2aws-server` (Local Web Canvas). Mutating proposals (`p2a_propose_*`, `p2a_generate_architecture_preview`, `p2a_import_*`, `p2a_discover_preview`, `p2a_preview_finding_autofix`, `p2a_compare_workspace_drift`, `p2a_request_*`) always persist as `pending_approval` and never auto-commit without explicit human approval in Local Web Canvas or `prompt2aws proposals approve <id>`.

---

## Step 1: Install or Locate the Binaries

Download the release archive for your OS (`prompt2aws` + `prompt2aws-server` + `prompt2aws-mcp`) or build from source:

### Windows (PowerShell)

```powershell
# Using a release archive extracted into C:\tools\prompt2aws
$env:Path = "C:\tools\prompt2aws;$env:Path"

# Or build from source (llvm-mingw toolchain helper)
. .\scripts\windows-gnu-env.ps1
cargo build --release -p prompt2aws-cli -p prompt2aws-mcp --features aws-live
```

### macOS / Linux (`bash` / `zsh`)

```bash
# Using a release archive extracted into ~/.local/bin (or /usr/local/bin)
export PATH="$HOME/.local/bin:$PATH"

# Or build from source
cargo build --release -p prompt2aws-cli -p prompt2aws-mcp --features aws-live
```

> If `prompt2aws-mcp` is not on your `PATH`, replace `"command": "prompt2aws-mcp"` in the generated JSON with the full path to `prompt2aws-mcp` (or `prompt2aws-mcp.exe` on Windows).

---

## Step 2: Generate & Paste Client Configuration

Use the read-only `prompt2aws mcp-config` subcommand to print ready-to-paste JSON for your client with resolved `--workspace` and `--db` paths (it never modifies external client config files):

```bash
# Generate config for your workspace (defaults --db to <workspace>/.prompt2aws/prompt2aws.sqlite)
prompt2aws mcp-config --client claude --workspace /path/to/your/aws-project
prompt2aws mcp-config --client claude-code --workspace /path/to/your/aws-project
prompt2aws mcp-config --client vscode --workspace /path/to/your/aws-project
prompt2aws mcp-config --client cursor --workspace /path/to/your/aws-project
prompt2aws mcp-config --client windsurf --workspace /path/to/your/aws-project
prompt2aws mcp-config --client antigravity --workspace /path/to/your/aws-project
# Validate generated config against workspace policy & binary path
prompt2aws mcp-config --client cursor --workspace /path/to/your/aws-project --profile architect --verify
```

On Windows PowerShell:

```powershell
prompt2aws mcp-config --client antigravity --workspace D:\Projects\my-aws-arch
```

You can also reference the multi-client snippet bundle in [`examples/mcp-config.example.json`](../examples/mcp-config.example.json) or individual templates in [`integrations/mcp/`](../integrations/mcp/README.md).

### Client Config File Locations

| Client | `--client` preset | Windows Path | macOS Path | Linux Path |
| :--- | :--- | :--- | :--- | :--- |
| **Claude Desktop** | `claude` | `%APPDATA%\Claude\claude_desktop_config.json` | `~/Library/Application Support/Claude/claude_desktop_config.json` | `~/.config/Claude/claude_desktop_config.json` |
| **Claude Code** | `claude-code` | `%USERPROFILE%\.claude.json` (or `.mcp.json`) | `~/.claude.json` (or `.mcp.json`) | `~/.claude.json` (or `.mcp.json`) |
| **VS Code** | `vscode` | `.vscode\mcp.json` | `.vscode/mcp.json` | `.vscode/mcp.json` |
| **Cursor** | `cursor` | `%USERPROFILE%\.cursor\mcp.json` (or `.cursor\mcp.json` in repo) | `~/.cursor/mcp.json` (or `.cursor/mcp.json`) | `~/.cursor/mcp.json` (or `.cursor/mcp.json`) |
| **Windsurf** | `windsurf` | `%USERPROFILE%\.codeium\windsurf\mcp_config.json` | `~/.codeium/windsurf/mcp_config.json` | `~/.codeium/windsurf/mcp_config.json` |
| **Antigravity** | `antigravity` | `%USERPROFILE%\.gemini\antigravity\mcp_config.json` | `~/.gemini/antigravity/mcp_config.json` | `~/.gemini/antigravity/mcp_config.json` |
| **Cline** | `cline` | VS Code Cline `cline_mcp_settings.json` | VS Code Cline `cline_mcp_settings.json` | VS Code Cline `cline_mcp_settings.json` |

---

## Step 3: Verify with `tools/list` Smoke Test

Run a bounded `stdio` handshake (`initialize` -> `notifications/initialized` -> `tools/list`) to confirm `prompt2aws-mcp` boots cleanly and exposes all `44` tools:

### macOS / Linux

```bash
printf '%s\n' \
  '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26","clientInfo":{"name":"quickstart-smoke"}}}' \
  '{"jsonrpc":"2.0","method":"notifications/initialized","params":{}}' \
  '{"jsonrpc":"2.0","id":2,"method":"tools/list","params":{"limit":200}}' \
  | prompt2aws-mcp --workspace .
```

### Windows PowerShell

```powershell
@(
  '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26","clientInfo":{"name":"quickstart-smoke"}}}'
  '{"jsonrpc":"2.0","method":"notifications/initialized","params":{}}'
  '{"jsonrpc":"2.0","id":2,"method":"tools/list","params":{"limit":200}}'
) | & prompt2aws-mcp --workspace .
```

Expected output on `stdout`:
- Response `id: 1` includes `"protocolVersion":"2025-03-26"` and `capabilities.experimental.edge_description: true`.
- Response `id: 2` includes `"tools"` with `44` registered `p2a_*` tools (when `--toolsets all`, the default).

---

## Hardening Flags & Environment Variables

### `--read-only` Mode (Zero Workspace/DB Writes)

Pass `--read-only` to enforce pre-dispatch rejection of all `ToolExecutionPolicy::MutatesWorkspaceOrDb` tools while keeping read, validation, Well-Architected review, pricing, simulation, drift inspection, and read-only AI Q&A (`p2a_ask_architecture`) available:

```bash
prompt2aws mcp-config --client cursor --workspace . --read-only
```

### `--toolsets` Filtering

Restrict exposed tools, resources, and prompts to specific logical toolsets (`all` or a comma-separated subset of `core`, `workbench`, `eca`, `ai`, `lifecycle`):

```bash
# Only core inspection/export + ECA Well-Architected/IaC/Drift tools
prompt2aws mcp-config --client windsurf --workspace . --read-only --toolsets core,eca
```

| Toolset | Scope |
| :--- | :--- |
| `core` | Document/topology reads, catalog search, schema/AWS validation, patch proposals, proposal commit, export, versions/pages/duplicate |
| `lifecycle` | Proposal listing/inspection, audit event reads, document delete requests |
| `ai` | Read-only architecture Q&A (`p2a_ask_architecture`), AI edit proposals, model profile readiness |
| `workbench` | Sample creation, Terraform/CFN/CDK preview, offline pricing, discrete-event simulation, cloud discovery preview, layout summary |
| `eca` | 6-pillar Well-Architected review, guardrails, offline HCL validation, IaC/CFN import previews, drift comparison & autofix previews |

### Additional `prompt2aws-mcp` Flags & Environment Variables

- `--profile <full|minimal|reviewer|architect|iac>`: scoped toolset/read-only preset.
- `--enable-mcp-apps`: enable interactive MCP Apps UI resources (`diagram_viewer`, `proposal_diff`).
- Streamable HTTP `/mcp` (optional): run `prompt2aws-server --enable-mcp-http --workspace <DIR>` (default OFF unless `--enable-mcp-http` is passed).
- `--max-active <1..=16>` (default `4`): bounded concurrent worker semaphore.
- `--deadline-secs <5..=600>` (default `120`): per-request execution deadline.
- `--catalog <DIR>` or `P2A_CATALOG_DIR`: path to a synced AWS Architecture Icons catalog directory.
- `P2A_WORKSPACE_DIR` / `P2A_DB_PATH`: default overrides when `--workspace` / `--db` are omitted (CLI flags always take precedence over environment variables).
- `P2A_CACHE_DIR`: overrides the default local AWS icon cache directory.
