<p align="center">
  <img src="docs/assets/logo.svg" alt="prompt2aws Logo" width="140" />
</p>

<h1 align="center">prompt2aws</h1>

<p align="center">
  <strong>Local-First, AWS-First Semantic Architecture Workbench Written in Rust</strong>
  <br />
  Design, validate, review, simulate, sandbox, export, and drift-check AWS architectures from natural language, IaC, Mermaid, or diagram screenshots — 100% locally and deterministically.
</p>

<p align="center">
  <a href="#overview">Overview</a> •
  <a href="#ai-agent-guide-guide-md">AI Agent Guide</a> •
  <a href="#local-web-canvas-overview">Web Canvas</a> •
  <a href="#key-capabilities">Capabilities</a> •
  <a href="#architecture">Architecture</a> •
  <a href="#quick-start">Quick Start</a> •
  <a href="#quality-gates--security">Quality Gates</a>
</p>

<p align="center">
  <img src="https://img.shields.io/badge/version-0.2.0-blue?style=flat-square" alt="Version 0.2.0" />
  <img src="https://img.shields.io/badge/license-MIT-green?style=flat-square" alt="MIT License" />
  <img src="https://img.shields.io/badge/Rust-1.89%2B-orange?style=flat-square&logo=rust" alt="Rust 1.89+" />
  <img src="https://img.shields.io/badge/Templates-50%20AWS-ff9900?style=flat-square" alt="50 AWS Templates" />
  <img src="https://img.shields.io/badge/CLI-40%20Commands-38bdf8?style=flat-square" alt="40 CLI Commands" />
  <img src="https://img.shields.io/badge/MCP-48%20Tools-8b5cf6?style=flat-square" alt="48 MCP Tools" />
</p>

<p align="center">
  <img src="docs/assets/web-canvas-demo.png" alt="prompt2aws Local Web Canvas rendering AWS Workload with Traffic Playback & Chaos Kill" width="880" />
</p>

---

## Overview

`prompt2aws` is an open-source, **local-first, AWS-first semantic architecture workbench** written in Rust. One pure-Rust Hexagonal core powers **exactly three supported entrypoints** — **Local Web Canvas**, **CLI**, and **MCP Server** — with zero cloud accounts, Docker, or telemetry required to design, validate, review, simulate, and export AWS architectures.

Unlike generic AI diagram generators that guess pixel coordinates or raw XML, `prompt2aws` enforces strict separation between **semantic topology** and **deterministic layout**:

- **Topology ≠ Layout:** AI emits only structured semantic `TopologyPatch` diffs (never coordinates, waypoints, or XML). Dragging, resizing, or routing wires on Canvas writes strictly to `layout_overrides` while keeping `topology_fingerprint` invariant.
- **Deterministic Rust Layout (`LAYOUT_ENGINE_VERSION = 2`):** Pure integer inside-out compound layout and 4-direction LCA orthogonal edge routing (`p2a-layout`), shared identically across Local Web Canvas, PDF/SVG/PNG/Draw.io exports, and CLI/MCP.
- **Offline-First & Private (SQLite WAL `v9`):** Canonical storage uses local SQLite WAL (`v9` with logical Undo/Redo `document_history_cursor`, reasoning controls, and 24h AWS quote cache), zero `localStorage`/`sessionStorage`, volatile RAM session BYOK keys, and OS Keyring profiles.
- **Approval-Gated Safety:** AI edits, version restores, destructive deletes, cloud discovery imports, drift sync merges, and MiniStack Sandbox changes always preview diffs first and require explicit human approval — `prompt2aws` never auto-commits AI output and never runs `terraform apply`.

---

## AI Agent Guide (`GUIDE.md`)

> **Load [`GUIDE.md`](GUIDE.md) into ChatGPT, Claude, Cursor, Gemini, Antigravity, Codex, Windsurf, or Cline.**
>
> [`GUIDE.md`](GUIDE.md) is the single-source, zero-hallucination operating manual for both human users and external AI coding agents. It maps every exact UI label, CLI command & flag (`40` visible commands), MCP tool (`48` tools / `5` toolsets / `5` prompts / `9` resource templates), HTTP route, environment variable, and end-to-end decision-tree playbook directly against the current codebase.
>
> Contributors should also read [`CONTRIBUTING.md`](CONTRIBUTING.md) for the 11 Architecture Gates and crate boundary rules.

---

## Local Web Canvas Overview

Launch `prompt2aws-server` and open `http://127.0.0.1:47831` — a thin React 19 + React Flow UI backed by Rust `LayoutResult`:

| Area | Highlights |
| :--- | :--- |
| **Top Toolbar** | `prompt2aws` Home brand, `My Canvases` switcher, **`Templates`** (`50` curated AWS templates across 5 groups + blank canvas with level stars & service icons), `Canvas \| Tools` switcher, **`Import`** (`.p2a.yaml`/`.json`, Draw.io, Mermaid, `.tf`/CFN), **`Export`** (SVG, PNG 1x/2x, **PDF & PDF Multipage**, Draw.io, Mermaid, **Architecture Spec `.md`**, ZIP bundles), and **`API Keys`** (AI BYOK, AWS SSO, MiniStack). |
| **Left Dock & Panels** | `AWS Catalog` (drag-and-drop), `Outline`, **`AI Architect`** (Generate/Patch/Ask + Vision 2-Pass + Long-Spec + 12 providers), **`Ask AI`**, **`Mermaid Import`** preview, **`MiniStack Sandbox`** (loopback deploy/teardown + 8 interactive Mini-Consoles + Hybrid Simulation), `Auto Layout`, `Add Node` / annotations, `Undo` / `Redo` / `Delete`, **`MiniMap`**, **`Traffic Playback & Chaos Kill`** (live packet flow + kill nodes with instant downstream cutoff & `NO TRAFFIC` dimming), **`Collab`** (WebRTC P2P E2EE), **`Tour Guide`** (**14 interactive steps**), and **`Setting`** (Light/Dark/System, Node `Icon`/`Card` view, Animated Connectors, MCP HTTP Token, AWS Icons, About). |
| **Canvas UX** | Smart **Alignment Guides**, clickable **Alignment & Animated Connectors**, compact `Icon`/`Card` nodes, inline multi-page rename, right-click quick connect, dismissible toasts, and MCP Approval Inbox (`MCP` badge). |
| **6 Analysis & Cloud Workbenches** | **`Findings`** (38 Well-Architected rules, 1-click Auto-Fix + Cost Delta, Waivers, Live AWS Governance), **`Drift`** (IDE syntax-highlighted editor, Live Cloud Compare, workspace files, 2-way 3-step atomic sync), **`Terraform`** (HCL/CloudFormation/CDK TS IDE view, static+sandbox validation, AI Enhance diff), **`Pricing`** (auto-synced official AWS Public Bulk Price List, Workload Presets, What-If mode, Live AWS Price List API), **`Simulation`** (v2 RPS/Burst/Routing/Control-Flow + What-If Fault Injection), **`Discovery`** (Mock/MiniStack/AWS Live + inline AWS SSO). |

---

## Key Capabilities

| Domain | What You Get |
| :--- | :--- |
| **AI & Vision 2-Pass** | OpenAI & Compatible, Anthropic & Compatible, Gemini, AWS Bedrock, Ollama (local), Mock. Supports `Standard`, `Long`, `UltraLong` multi-page specs, `Distill to Brief`, image-to-diagram Vision 2-Pass, bounded self-healing, and rich `Edge.description` (`16 KiB`/edge). |
| **High-Fidelity Exports & Spec** | Pure SVG (zero `<foreignObject>`), `1x–4x` PNG (`resvg` + embedded `Roboto-Regular.ttf`), single & multi-page **PDF**, Draw.io XML (`drawio` / `drawio-multipage`), Mermaid (`.mmd`), canonical YAML/JSON, ZIP bundles, and **Architecture Specification (`.md`)** offline or AI-enhanced. |
| **Import & 50 Templates** | Round-trip Draw.io XML, Mermaid (`flowchart` & `sequenceDiagram`), Terraform HCL, Terraform JSON, CloudFormation, canonical `.p2a.yaml`/`.json`, plus **50 built-in AWS templates** across 5 tiers. |
| **Review, Pricing & Simulation** | `38` Well-Architected rules (`aws-wa-guardrails/1.2`), 6 pillars, Auto-Fix with `cost_delta`, SARIF 2.1.0, Official AWS Bulk Price List auto-sync + 24h SQLite `v9` Live Price cache, and deterministic XorShift64 Simulation v2 with What-If Fault Injection. |
| **IaC, Drift & MiniStack** | Terraform HCL / CloudFormation / CDK TS baseline + AI Enhance, bi-directional 3-step atomic sync (`ADR-017`), AWS Live / SSO / MiniStack discovery, and strictly loopback-only **MiniStack Local Sandbox** (`plan`, `deploy`, `teardown`, 8 Mini-Consoles, Hybrid Simulation). |
| **CLI (`40` Commands) & MCP (`48` Tools)** | Thin Clap CLI (`40` visible + `1` hidden subcommand) with structured JSON errors, exit codes, and built-in `prompt2aws update` (`--check`, `--yes`, `--rollback`); MCP Server (`stdio` + Streamable HTTP `/mcp`, `2026-07-28` / `2025-06-18` / `2025-03-26`) with `48` typed tools across `5` toolsets, `9` resource templates, `5` prompts, and opt-in MCP Apps UI. |
| **Self-Update & Safe Restart** | Automatic background release check with prominent Top Toolbar `Update` button next to `Import` (turns green `Update vX.Y.Z` with pulsing dot + dismissible banner when a newer GitHub Release exists), SHA-256 verified atomic binary replacement + `*.prev` rollback, and SQLite WAL-checkpointed graceful restart preserving all diagrams, history, and OS Keyring keys. |

---

## Architecture

`prompt2aws` is a **Rust modular monolith** enforcing strict **Hexagonal / Clean Architecture** boundaries verified automatically by **11 Architecture Gates (`4.0`)**:

```mermaid
flowchart TB
    subgraph Entrypoints["Inbound Entrypoints (Thin Adapters)"]
        CLI["prompt2aws CLI<br/>(40 visible commands)"]
        WEB["Local Web Canvas<br/>(Axum + React Flow + Tailwind)"]
        MCP["prompt2aws-mcp<br/>(stdio & Streamable HTTP · 48 Tools / 5 Toolsets)"]
    end

    APP["p2a-application<br/>(11 Narrow Facades, CAS Concurrency, Policy & Approval Gates)"]
    PORTS["p2a-ports<br/>(Segregated Pure Traits)"]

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
        ADAPT["p2a-adapters<br/>(AI / AWS Live / MiniStack / Pricing & Icon Sync)"]
        SQLITE["p2a-persistence<br/>(SQLite WAL v9 + History Cursor + Lease)"]
        SEC["p2a-security<br/>(OS Keyring + OsEntropy + Pinned SSRF Policy)"]
    end

    CLI & WEB & MCP --> APP
    APP --> Core
    APP --> PORTS
    INFRA --> ADAPT & SQLITE & SEC
    INFRA -.wires.-> PORTS
```

**13 Pure Core Crates (zero OS / network / Tokio / SQLite / keyring / `getrandom` dependencies):** `p2a-schema`, `p2a-catalog` (`default = []`; `zip` gated behind opt-in `archive`), `p2a-validator`, `p2a-layout`, `p2a-export` (`--no-default-features`), `p2a-iac`, `p2a-well-architected`, `p2a-drift`, `p2a-simulation`, `p2a-ports`, `p2a-security-core`, `p2a-ai`, `p2a-application` (verified individually against a pure-core resolved allowlist, `ADR-016`, `ADR-022`).

---

## Quick Start

### Prerequisites

- **Rust** `1.89+` (`cargo`, `rustc`, `rustfmt`, `clippy`) — static release binaries bundle the entire Web UI (`--features embed-web`) and need **no Node.js** to run.
- **Node.js** `20+` (`npm` — only if rebuilding `frontend/web` or running Playwright E2E).

### 1. Install Release Binaries (or Build from Source)

```bash
# Windows (PowerShell)
.\scripts\install.ps1

# Linux / macOS
sh ./scripts/install.sh
```

Or build directly from source (Windows GNU users: dot-source `. .\scripts\windows-gnu-env.ps1` first):

```bash
# Build frontend production assets once, then compile standalone release binaries
cd frontend/web && npm ci && npm run build && cd ../..
cargo build --release -p prompt2aws-server --features embed-web,aws-live,mcp-http
cargo build --release -p prompt2aws-cli --features aws-live
cargo build --release -p prompt2aws-mcp --features aws-live
```

### 2. Launch Local Web Canvas (One Command)

```bash
# Standalone single binary with embedded Web UI + AWS Live + Streamable HTTP MCP
./target/release/prompt2aws-server --port 47831 --print-url
```

Open `http://127.0.0.1:47831` in your browser. For UI development with live disk reloads:

```bash
cargo run -p prompt2aws-server --features aws-live,mcp-http -- --web-dir frontend/web/dist --auto-port --print-url
```

### 3. CLI & MCP Quick Examples

```bash
# Validate, review (38 WA rules), export PDF / Architecture Spec .md, and simulate v2
prompt2aws validate fixtures/schema/aws-workload-discovery.p2a.yaml
prompt2aws review fixtures/schema/aws-workload-discovery.p2a.yaml --budget 300
prompt2aws render fixtures/schema/aws-workload-discovery.p2a.yaml --format pdf --out architecture.pdf
prompt2aws spec fixtures/schema/aws-workload-discovery.p2a.yaml --out architecture-spec.md --yes
prompt2aws simulate fixtures/schema/aws-workload-discovery.p2a.yaml --seed 42 --rps 120 --routing-mode single-path --json
prompt2aws sandbox plan fixtures/schema/aws-workload-discovery.p2a.yaml --json
prompt2aws import mermaid architecture.mmd --out imported.p2a.yaml --yes

# Connect any MCP client (Claude Desktop, Cursor, Windsurf, Antigravity, VS Code, Claude Code, Cline, Zed, Codex, Gemini CLI)
prompt2aws mcp-config --client cursor --profile architect --verify
prompt2aws-mcp --workspace . --profile architect
```

See [`integrations/mcp/README.md`](integrations/mcp/README.md) and [`integrations/mcp/SKILL.md`](integrations/mcp/SKILL.md) for full MCP client setup templates.

---

## Quality Gates & Security

```bash
# Architecture Gates 4.0 (11/11 Hexagonal, Pure-Core, Entropy, Lease, AST Lint, SSOT Parity, Audit)
pwsh ./scripts/check-architecture-gates.ps1

# Format, strict clippy, and full workspace test suite
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo test --workspace --all-features

# Pure-core isolation & contract-derived release manifest (DB v9, 48 MCP tools)
cargo check -p p2a-export --no-default-features
cargo check -p p2a-catalog --no-default-features
pwsh ./scripts/generate-release-manifest.ps1 -CheckOnly

# Frontend typecheck, AST lint, Vitest, production build & strict bundle budget
cd frontend/web && npm run typecheck && npm run lint && npx vitest run --maxWorkers=1 && npm run build && node scripts/check-bundle-budget.mjs && cd ../..
```

- **Zero Telemetry & Zero Browser Storage:** No `localStorage`, `sessionStorage`, cookies, or external trackers.
- **Credential Isolation & SSRF Defense:** Session BYOK and AWS SSO temporary credentials live strictly in volatile server RAM; persistent keys live in OS Keyring. All outbound calls use DNS-pinned `OutboundNetPolicy`; MiniStack Sandbox enforces strict loopback (`127.0.0.1` / `localhost` / `[::1]`).
- **No Unapproved Side Effects:** AI edits, restores, deletes, discovery merges, and drift syncs require explicit approval; `terraform apply` is never executed.

---

## Documentation & Policies

- [GUIDE.md](GUIDE.md) — Complete User & AI Agent Guide (exact UI map, CLI, MCP, HTTP routes, playbooks).
- [CONTRIBUTING.md](CONTRIBUTING.md) — Development setup, crate boundaries, and pre-PR checklist.
- [SECURITY.md](SECURITY.md) — Threat model, trust boundaries, and vulnerability reporting.
- [docs/RELEASE_SECURITY_AND_RECOVERY.md](docs/RELEASE_SECURITY_AND_RECOVERY.md) — Release manifest, CycloneDX SBOMs, and DB `v9` recovery guide.
