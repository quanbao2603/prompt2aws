<p align="center">
  <img src="docs/assets/logo.svg" alt="prompt2aws Logo" width="140" />
</p>

<h1 align="center">prompt2aws</h1>

<p align="center">
  <strong>Local-First, AWS-First Semantic Architecture Workbench Written in Rust</strong>
  <br />
  Design, validate, review, simulate, export, and drift-check AWS architectures from natural language, IaC, or diagram images — locally and deterministically.
</p>

<p align="center">
  <a href="#overview">Overview</a> •
  <a href="#features">Features</a> •
  <a href="#architecture">Architecture</a> •
  <a href="#getting-started">Getting Started</a> •
  <a href="#tech-stack">Tech Stack</a> •
  <a href="#how-to-use">How to Use</a> •
  <a href="#quality-gates--verification">Quality Gates</a> •
  <a href="#privacy--security">Security</a> •
  <a href="#contributing">Contributing</a> •
  <a href="#license">License</a>
</p>

<p align="center">
  <img src="https://img.shields.io/badge/version-0.1.0-blue?style=flat-square" alt="Version 0.1.0" />
  <img src="https://img.shields.io/badge/license-MIT-green?style=flat-square" alt="MIT License" />
  <img src="https://img.shields.io/badge/Rust-1.89%2B-orange?style=flat-square&logo=rust" alt="Rust 1.89+" />
  <img src="https://img.shields.io/badge/Web-React%2019%20%7C%20React%20Flow%20%7C%20Tailwind-38bdf8?style=flat-square&logo=react" alt="React 19, React Flow & Tailwind" />
  <img src="https://img.shields.io/badge/AI-OpenAI%20%7C%20Anthropic%20%7C%20Gemini%20%7C%20Bedrock%20%7C%20Ollama-f59e0b?style=flat-square" alt="Multi-Provider AI" />
  <img src="https://img.shields.io/badge/MCP-38%20Tools-8b5cf6?style=flat-square" alt="38 MCP Tools" />
</p>

<p align="center">
  <img src="docs/assets/web-canvas-demo.jpg" alt="prompt2aws Local Web Canvas rendering AWS Workload Discovery" width="880" />
</p>

---

## Overview

`prompt2aws` is an open-source, **local-first, AWS-first semantic architecture workbench** written in Rust. One pure-Rust Hexagonal core powers four thin entrypoints — **Local Web Canvas**, **CLI**, **MCP Server**, and **Tauri v2 Desktop** — with zero cloud accounts, Docker, or telemetry required to design, validate, review, simulate, and export architectures.

Unlike generic LLM diagram generators that ask a language model to guess pixel coordinates or raw Draw.io XML, `prompt2aws` enforces a strict separation between **semantic topology** and **deterministic layout**:

- **Topology ≠ Layout:** AI emits only structured semantic `TopologyPatch` diffs (never coordinates, waypoints, or XML). Dragging, resizing, or routing wires on Canvas writes strictly to `layout_overrides` while keeping `topology_fingerprint` invariant.
- **Deterministic Rust Layout (`LAYOUT_ENGINE_VERSION = 2`):** Pure integer inside-out compound layout and 4-direction LCA orthogonal edge routing (`p2a-layout`), shared identically between Local Web Canvas and SVG/PNG/Draw.io exports.
- **Offline-First & Private:** Canonical storage uses local SQLite WAL (`v7` with `document_history_cursor` for logical Undo/Redo), zero `localStorage`/`sessionStorage`, volatile RAM session BYOK keys, and OS Keyring profiles.
- **Approval-Gated Safety:** AI edits, version restores, destructive deletes, discovery imports, drift sync merges, and IaC writes always preview diffs first and require explicit human approval — `prompt2aws` never auto-commits AI output and never runs `terraform apply`.

---

## Features

### Multi-Provider Semantic AI & Vision 2-Pass (`p2a-ai-prompt/8`)

- **BYOK Providers:** Supports **OpenAI & OpenAI-Compatible**, **Anthropic & Anthropic-Compatible**, **Google Gemini**, **AWS Bedrock**, **Ollama** (local offline), and deterministic **Mock**.
- **Modes (`Generate`, `Patch`, `Ask`) & Vision 2-Pass:** Generate multi-tier or serverless architectures from text/PRDs (`Standard`, `Long`, `UltraLong` staged decomposition), apply targeted semantic patches onto existing diagrams, ask read-only architecture questions, or reconstruct editable diagrams from architecture screenshots.
- **Bounded Self-Healing & Quality Refinement:** Validates schema, AWS container/scope hierarchy (`Global` services in `aws_account` outside `region`, Regional serverless without fabricated VPC/NAT, External/Actor nodes outside `aws_cloud`), parallel CloudWatch observability (`Logs` vs native `Alarm`), `Orchestrator`/`Agent` bidirectional evidence-read edges, and IAM least-privilege edge hygiene (attaching `IAM Roles` only to compute principals and storing IAM action constraints in `Edge.description`), followed by a surgical fallback-safe Round 2 refinement pass.
- **Rich `Edge.description` (Q2):** Additive backward-compatible metadata (`16 KiB`/edge, `256 KiB`/AI page, `1 MiB`/document) preserving security/API/IAM rules alongside concise visual edge labels (`<= 42` chars).

### Interactive Local Web Canvas & Desktop (`Tauri v2`)

- **Interactive React Flow Shell:** Thin React 19 UI over Rust `LayoutResult` — click the top-left `prompt2aws` brand button anytime to return Home while keeping saved canvases accessible under `My Canvases`, double-click inline rename, Quick Search (`Ctrl+K`), atomic duplicate (`Ctrl+D`), Snap-to-Grid, MiniMap, keyboard-accessible Properties Inspector, and multi-page tabs (`addPage`, `renamePage`, `deletePage`).
- **7 Built-In Templates:** `blank` plus 6 curated AWS examples (including `AWS Workload Discovery` and `Serverless Incident Remediation`).
- **Logical Undo/Redo & Version History:** Persistent parent-chain `document_history_cursor` in SQLite `v7` across page mutations, plus visual Version Diff previews and approval-gated restore.
- **Tauri v2 Desktop Parity (`ADR-018`):** In-process `DesktopIpcBridge` sharing the exact Rust `AppServices` layer, bounded event polling, and explicit typed `501 DESKTOP_IPC_UNSUPPORTED` for routes only available on HTTP/CLI.

### High-Fidelity Exports & Round-Trip Draw.io Import

- **SVG Export:** Clean vector output (zero `<foreignObject>`, XML-escaped `<title>`/`<desc>`, preserves `Edge.description`).
- **PNG Raster Export:** `1x–4x` high-DPI rasterization (`resvg`, gated behind the optional `png` feature).
- **Draw.io XML (`mxfile` / `drawio-multipage`):** Plain diff-friendly UTF-8 `<mxfile>` XML (single page or all pages) with opaque-cell preservation and round-trip `.drawio` / `.xml` import.
- **Mermaid, Canonical YAML/JSON & ZIP Bundles:** Export `.mmd`, `.p2a.yaml`, `.p2a.json`, or multi-page `svg_zip` / `png_zip` bundles with honest fidelity warnings (`EXPORT_FIDELITY_EDGE_DESCRIPTION_OMITTED`) on lossy projections.

### AWS Well-Architected Review, Pricing & Bounded Simulation

- **6-Pillar Well-Architected Review & Guardrails (`23` Rules):** Deterministic offline scoring (`ruleset_hash` attested) across Operational Excellence, Security, Reliability, Performance Efficiency, Cost Optimization, and Sustainability (`Pass | Fail | Unknown | NotApplicable`), SARIF export, monthly cost guardrails, and 1-click Auto-Fix Canvas Diff Preview with Cost Delta.
- **Offline AWS Cost Estimator & What-If Mode:** Region/SKU/quantity cost breakdown without cloud credentials, plus interactive What-If editing with CAS revision control.
- **Bounded Discrete-Event Simulation:** Deterministic seeded simulation (`--seed`) surfacing latency/throughput bottlenecks and highlighting affected nodes directly on Canvas.

### IaC Projection, Bi-Directional Drift & Cloud Discovery

- **Terraform HCL, CloudFormation & CDK:** Export starter IaC previews (`Terraform HCL`, `CloudFormation YAML`, `AWS CDK TS`) and run pure-Rust HCL static security validation + sandboxed IaC CLI validation (`crates/p2a-adapters/src/iac_sandbox.rs`).
- **Canonical Drift & Atomic Sync (`ADR-017`):** Compare Diagram vs Terraform HCL / `terraform show -json` / CloudFormation / CDK (`SourceGraph`), inspect `stale_candidate` conflicts, and apply approval-gated 2-way sync under single-owner `WorkspaceLeasePort` and 3-way `prior_manifest` SHA-256 verification.
- **AWS Live & MiniStack Discovery:** Scan live AWS (`aws-live`) or local MiniStack endpoints with SSRF-pinned DNS validation and preview changes on Canvas before committing.

### MCP Server (`38` Tools) & CLI (`25` Subcommands)

- **MCP (`stdio` JSON-RPC 2.0, `MCP 2025-03-26`):** `38` versioned tools across `core`, `lifecycle`, `ai`, `workbench`, and `eca` toolsets, `10` zero-mutation resource URI shapes, `5` advisory prompts, `capabilities.experimental.edge_description`, one-time HMAC approval tokens, `mcp-agent:<client>` audit tagging, and live WAL SSE integration into Web Canvas's **MCP Approval Inbox**.
- **Thin Clap CLI (`25` Visible Subcommands):** `validate`, `layout`, `fingerprint`, `format`, `export-json-schema`, `auth`, `icons`, `render`, `import`, `generate`, `edit`, `ask`, `models`, `discover`, `terraform`, `price`, `simulate`, `review`, `guardrails`, `iac`, `sync`, `proposals`, `init`, `docs` (`workspace`), `doctor`.

---

## Architecture

`prompt2aws` is a **Rust modular monolith** enforcing strict **Hexagonal / Clean Architecture** boundaries and verified automatically by **11 Architecture Gates (`3.0`)**:

```mermaid
flowchart TB
    subgraph Entrypoints["Inbound Entrypoints (Thin Adapters)"]
        CLI["prompt2aws CLI<br/>(25 visible subcommands)"]
        WEB["Local Web Canvas<br/>(Axum + React Flow + Tailwind)"]
        MCP["prompt2aws-mcp<br/>(stdio JSON-RPC · 38 Tools / 5 Toolsets)"]
        DESKTOP["prompt2aws-desktop<br/>(Tauri v2 In-Process IPC)"]
    end

    APP["p2a-application<br/>(Use Cases, CAS Concurrency, Policy & Approval Gates)"]
    PORTS["p2a-ports<br/>(Outbound Traits)"]

    subgraph Core["Pure Rust Domain Core (13 Pure Core Crates)"]
        SCHEMA["p2a-schema"]
        CATALOG["p2a-catalog"]
        VALID["p2a-validator"]
        LAYOUT["p2a-layout"]
        EXPORT["p2a-export"]
        IAC["p2a-iac"]
        WA["p2a-well-architected"]
        DRIFT["p2a-drift"]
        SIM["p2a-simulation"]
        SECCORE["p2a-security-core"]
        AI["p2a-ai"]
    end

    subgraph Infra["Infrastructure & Outbound Adapters"]
        INFRA["p2a-infrastructure<br/>(Composition Root)"]
        ADAPT["p2a-adapters<br/>(OpenAI / Anthropic / Gemini / Ollama / Bedrock / AWS Live / MiniStack)"]
        SQLITE["p2a-persistence<br/>(SQLite WAL v7 + History Cursor + Lease)"]
        SEC["p2a-security<br/>(OS Keyring + OsEntropy + Pinned SSRF Policy)"]
    end

    CLI & WEB & MCP & DESKTOP --> APP
    APP --> Core
    APP --> PORTS
    INFRA --> ADAPT & SQLITE & SEC
    INFRA -.wires.-> PORTS
```

**13 Pure Core Crates (zero OS / network / Tokio / SQLite / keyring / `getrandom` dependencies):** `p2a-schema`, `p2a-catalog` (`default = []`; `zip` gated behind opt-in `archive`), `p2a-validator`, `p2a-layout`, `p2a-export` (`--no-default-features`), `p2a-iac`, `p2a-well-architected`, `p2a-drift`, `p2a-simulation`, `p2a-ports`, `p2a-security-core`, `p2a-ai`, `p2a-application` (verified individually against a 54-package pure-core resolved allowlist, `ADR-016`).

---

## Getting Started

### Prerequisites

- **Rust** `1.89+` (`cargo`, `rustc`, `rustfmt`, `clippy`)
- **Node.js** `20+` (`npm` — required only when rebuilding `frontend/web` or running Playwright E2E)

### 1. Clone the Repository

```bash
git clone https://github.com/quanbao2603/prompt2aws.git
cd prompt2aws
```

> **Windows (`llvm-mingw`) note:** Before running `cargo` commands on Windows GNU, dot-source the bundled toolchain helper once per shell:
> ```powershell
> . .\scripts\windows-gnu-env.ps1
> ```

### 2. Run Local Web Canvas (Interactive UI)

Build the frontend bundle once and launch `prompt2aws-server` on `http://127.0.0.1:47831`:

```bash
# Build frontend production assets
cd frontend/web && npm ci && npm run build && cd ../..

# Option A: Serve dist/ dynamically from disk (recommended during UI development)
cargo build -p prompt2aws-server
./target/debug/prompt2aws-server --web-dir frontend/web/dist

# Option B: Compile everything into one standalone single-binary executable
cargo run -p prompt2aws-server --features embed-web
```

### 3. CLI Usage Examples

```bash
# Validate canonical .p2a.yaml (schema + catalog + AWS scope + best practices)
cargo run -p prompt2aws-cli -- validate fixtures/schema/aws-workload-discovery.p2a.yaml
cargo run -p prompt2aws-cli -- validate fixtures/schema/serverless_incident_remediation.p2a.yaml

# Run 6-pillar AWS Well-Architected review (23 rules) & realtime budget guardrails
cargo run -p prompt2aws-cli -- review fixtures/schema/aws-workload-discovery.p2a.yaml --budget 300
cargo run -p prompt2aws-cli -- guardrails fixtures/schema/aws-workload-discovery.p2a.yaml --strict --budget 300

# Generate Terraform preview, validate HCL offline & inspect drift
cargo run -p prompt2aws-cli -- terraform fixtures/schema/aws-workload-discovery.p2a.yaml
cargo run -p prompt2aws-cli -- iac validate path/to/terraform
cargo run -p prompt2aws-cli -- sync diff --diagram fixtures/schema/aws-workload-discovery.p2a.yaml --source path/to/terraform --kind terraform

# Render deterministic SVG, Draw.io XML (.drawio / .xml), or Mermaid (.mmd)
cargo run -p prompt2aws-cli -- render fixtures/schema/aws-workload-discovery.p2a.yaml --format svg --out architecture.svg
cargo run -p prompt2aws-cli -- render fixtures/schema/aws-workload-discovery.p2a.yaml --format drawio --out architecture.drawio
cargo run -p prompt2aws-cli -- render fixtures/schema/aws-workload-discovery.p2a.yaml --format drawio-multipage --out architecture.xml

# Run offline pricing estimate, deterministic simulation & read-only diagnostics
cargo run -p prompt2aws-cli -- price fixtures/schema/aws-workload-discovery.p2a.yaml
cargo run -p prompt2aws-cli -- simulate fixtures/schema/aws-workload-discovery.p2a.yaml --seed 42
cargo run -p prompt2aws-cli -- doctor --json
```

### 4. Configure BYOK AI Keys Safely (OS Keyring)

```bash
# Store provider keys securely in OS Keyring (masked prompt)
cargo run -p prompt2aws-cli -- auth set openai
cargo run -p prompt2aws-cli -- auth set gemini

# Inspect readiness without printing credentials
cargo run -p prompt2aws-cli -- auth status

# Dry-run an AI edit (never commits without explicit approval)
cargo run -p prompt2aws-cli -- edit fixtures/schema/aws-workload-discovery.p2a.yaml \
  "Add ElastiCache Redis in private subnet for session caching" \
  --provider mock --dry-run
```

### 5. Connect MCP Server (`prompt2aws-mcp`)

```bash
cargo run -p prompt2aws-mcp
```

See [`integrations/mcp/README.md`](integrations/mcp/README.md) and [`integrations/mcp/SKILL.md`](integrations/mcp/SKILL.md) for Claude Desktop, Cursor, Cline, and Antigravity client setup templates.

---

## Tech Stack

| Layer | Technologies |
| --- | --- |
| **Core & Architecture** | Rust `1.89+` modular monolith (`13` pure core crates, Hexagonal / Clean Architecture) |
| **Local HTTP Server** | `axum`, `tokio`, `tower-http`, SSE live progress & WAL sync, CSPRNG token rotation |
| **Web Canvas UI** | React `19`, TypeScript, Vite `6`, Tailwind CSS `v4`, `@xyflow/react` (`v13`, view-only renderer) |
| **Desktop Host** | Tauri `v2` (`apps/prompt2aws-desktop/src-tauri`) with in-process `DesktopIpcBridge` |
| **Persistence & Leasing** | SQLite WAL `v7` (`rusqlite`), atomic workspace FS, single-owner `FileWorkspaceLeaseManager` |
| **Security & SSRF Defense** | `p2a-security-core`, OS `keyring`, `OsEntropySource`, HMAC-SHA256 approval tokens, DNS-pinned `reqwest`/`ureq` |
| **Layout & Rendering** | `p2a-layout` (integer compound + orthogonal LCA routing), pure-Rust SVG / Draw.io `mxfile` XML / Mermaid, `resvg` PNG |
| **AI Providers** | OpenAI & Compatible, Anthropic & Compatible, Gemini, AWS Bedrock, Ollama (local), Mock |
| **IaC & Cloud Integration** | Pure-Rust Terraform/CFN/CDK projectors & drift (`p2a-iac`, `p2a-drift`), sandboxed IaC CLI runner, AWS Live & MiniStack adapters |
| **Agent Integration** | `prompt2aws-mcp` (`stdio` JSON-RPC 2.0, `MCP 2025-03-26`, `38` tools / `5` toolsets) |

---

## How to Use

1. **Start from Home or Load a Sample:** Click `Load AWS Sample`, import `.p2a.yaml` / `.drawio` / `.xml` / `.tf` / `.yaml`, or open **AI Architect**. You can click the `prompt2aws` logo in the top-left corner anytime to return Home without losing saved canvases.
2. **Generate or Patch with AI:** Open **AI** -> **+ Models** to add a session BYOK key (volatile RAM) or use an Ollama/Mock provider -> enter your prompt in **Generate** or **Patch** -> review the canvas visual diff and click **Approve & Commit**. (See [`docs/ARCHITECTURE_GENERATION_WORKFLOW.md`](docs/ARCHITECTURE_GENERATION_WORKFLOW.md) for best practices.)
3. **Refine Layout & Multi-Page Diagrams:** Drag containers/nodes or adjust edge waypoints (pinned cleanly in `layout_overrides`), click **Auto Layout** in the left dock to re-run Rust layout, or switch/create tabs at the bottom bar.
4. **Audit, Estimate Cost & Simulate:** Open **Tools** to run **Findings** (23 Well-Architected rules + 1-click Auto-Fix preview), **Pricing** (offline estimate & What-If mode), **Terraform** (HCL/CFN/CDK preview), **Drift**, **Simulation**, or **Discovery**.
5. **Export Anywhere:** Click **Export** to download high-resolution **PNG**, **SVG**, **Draw.io (`.drawio` — plain `mxfile` XML, renameable directly to `.xml`)**, **Mermaid (`.mmd`)**, **Canonical `.p2a.yaml` / `.p2a.json`**, or multi-page **ZIP bundles**.

---

## Quality Gates & Verification

```bash
# Automated Hexagonal, entropy, lease, parity & release-truth gates (11/11 Architecture Gates 3.0)
pwsh ./scripts/check-architecture-gates.ps1

# Rust format, strict clippy, full workspace tests (including offline denied-egress & fault-injection suites)
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo test --workspace --all-features

# Pure-core feature isolation checks (p2a-export without PNG, p2a-catalog without archive/zip)
cargo check -p p2a-export --no-default-features
cargo check -p p2a-catalog --no-default-features

# Contract-derived release manifest check (DB v7, 38 MCP tools, reproducible catalog SHA-256)
pwsh ./scripts/generate-release-manifest.ps1 -CheckOnly

# License & vulnerability audit
cargo deny check
cargo audit

# Frontend typecheck, AST lint, Vitest suite, production build & bundle budget gate (must run before src-tauri checks)
cd frontend/web && npm run typecheck && npm run lint && npm exec -- vitest run --maxWorkers=1 && npm run build && node scripts/check-bundle-budget.mjs && cd ../..

# Native Tauri Desktop boundary checks (after frontend/web/dist is built)
cargo check --manifest-path apps/prompt2aws-desktop/src-tauri/Cargo.toml
cargo clippy --manifest-path apps/prompt2aws-desktop/src-tauri/Cargo.toml --all-targets -- -D warnings
cargo test --manifest-path apps/prompt2aws-desktop/src-tauri/Cargo.toml
```

---

## Privacy & Security

- **Zero Telemetry & Zero Browser Storage:** `prompt2aws` runs 100% locally with no analytics trackers, no `localStorage`, and no `sessionStorage` (enforced by TypeScript AST lint `npm run lint` and Architecture Gate 8).
- **Safe Credential Isolation:** Session BYOK keys stay in volatile server RAM (`storage_mode` reported truthfully), while persistent keys live in the OS Keyring (`Windows Credential Manager` / `macOS Keychain` / `Linux Keyutils`) — never written to `.p2a.yaml`, logs, or prompts.
- **Connection-Bound SSRF & Local HTTP Defense:** Server binds `127.0.0.1` by default, enforces `Host`/`Origin`/CSP nonces with CSPRNG rotating session tokens, and pins validated DNS IPs at socket connection time across outbound adapters.
- **No Unapproved Side Effects:** AI responses, restores, discovery imports, and drift merges require explicit confirmation; `terraform apply` is never executed. See [SECURITY.md](SECURITY.md) for threat model details and vulnerability reporting.

---

## Documentation & Policies

- [CONTRIBUTING.md](CONTRIBUTING.md) — Development setup, crate boundaries, and mandatory pre-PR checklist.
- [SECURITY.md](SECURITY.md) — Security architecture, local-first trust boundaries, and vulnerability reporting.
- [docs/RELEASE_SECURITY_AND_RECOVERY.md](docs/RELEASE_SECURITY_AND_RECOVERY.md) — Release manifest, CycloneDX SBOM (workspace + `src-tauri`), code signing status, and DB `v7` / drift recovery.
- [docs/ARCHITECTURE_GENERATION_WORKFLOW.md](docs/ARCHITECTURE_GENERATION_WORKFLOW.md) — Recommended `Import -> Terraform` + `AI Patch` workflow and 4-part prompt checklist (`p2a-ai-prompt/8`).
- [docs/DEPENDENCY_RISK_REGISTER.md](docs/DEPENDENCY_RISK_REGISTER.md) — RustSec advisory tracking, 54-package pure-core resolved audit, and duplicate dependency disposition.
- [CHANGELOG.md](CHANGELOG.md) — Release and milestone history.
- [integrations/mcp/README.md](integrations/mcp/README.md) — MCP `2025-03-26` client templates, CLI flags, and protocol contract.

---

## Contributing

Contributions are welcome! Because `prompt2aws` enforces strict Hexagonal boundaries across `13` pure core crates, please read [CONTRIBUTING.md](CONTRIBUTING.md) before opening a pull request:

1. Fork the repository and create a feature branch (`git checkout -b feat/your-change`).
2. Follow the crate dependency rules (`apps/*` -> `p2a-application` -> `pure core` <- `p2a-infrastructure`/`adapters`) and keep `unwrap()`/`expect()`/`panic!()` out of production code.
3. Run the **Quality Gates & Verification** suite above (including `11/11` Architecture Gates, Rust clippy/tests, and `frontend/web` checks).
4. Open a Pull Request describing the architectural motivation and verification results.

---

## License

Licensed under the **MIT License** — see [LICENSE](LICENSE). Runtime-synced AWS Architecture Icons remain trademarks/assets of Amazon Web Services.

---

## Author

**quanbao2603**
- GitHub: [https://github.com/quanbao2603/prompt2aws](https://github.com/quanbao2603/prompt2aws)
- Issues & Feature Requests: [https://github.com/quanbao2603/prompt2aws/issues](https://github.com/quanbao2603/prompt2aws/issues)
