# prompt2aws

**Local-first, AWS-first semantic architecture workbench written in Rust.**

`prompt2aws` separates **semantic architecture topology** (which AI and humans edit) from **deterministic geometry & manual layout overrides** (computed strictly by Rust). One pure-Rust Hexagonal core powers five entrypoints: **CLI**, **Local Web Canvas (React Flow + Tailwind)**, **MCP Server**, **WASM Web Demo**, and **Desktop**.

![AWS Workload Architecture rendered by prompt2aws](docs/assets/aws-workload-demo.svg)

---

## Live WASM Playground (Zero-Backend Browser Demo)

> **Status (Plan B1 Placeholder):** `https://<github-username>.github.io/prompt2aws/` *(replace with your live GitHub Pages URL once enabled)*
>
> **How to publish via GitHub Pages (`.github/workflows/pages.yml`):**
> 1. Open **Settings → Pages → Build and deployment → Source** and select **GitHub Actions**.
> 2. Run **Actions → Deploy WASM Demo (GitHub Pages)** (`pages.yml`) on `main` (or publish a GitHub Release tag).
> 3. Run locally anytime with `pwsh ./scripts/build-wasm-demo.ps1` and serve `frontend/wasm-demo/` over HTTP.

The browser playground (`frontend/wasm-demo/` + `p2a-wasm`) executes **11/11 pure-Rust WASM capabilities** client-side with zero backend, zero network calls, and zero browser storage:
`SVG Preview` · `Layout JSON` · `Validation` · `Draw.io XML` · `Mermaid` · `Terraform HCL` · `Validate IaC/HCL` · `Well-Architected` · `Drift Compare` · `Pricing` · `Simulation`.

---

## Core Architectural Principles

- **Topology ≠ Layout:** AI only emits semantic `TopologyPatch` diffs (never coordinates, waypoints, or raw Draw.io XML). Drag-and-drop emits geometry-only `LayoutPatch` commands while keeping `topology_fingerprint` invariant.
- **Deterministic Rust Layout & Export:** Pure integer compound auto-layout and orthogonal obstacle-avoiding edge routing (`p2a-layout`) exporting crisp **SVG** (zero `<foreignObject>`), **PNG** (1x–4x), **Draw.io (`mxfile`)**, **Mermaid**, and **Terraform HCL** baseline previews.
- **Local-First & Offline-Capable:** Validation, compound layout, export, Well-Architected 6-pillar review, HCL static security checks, drift comparison, offline AWS cost estimation, bounded discrete-event simulation, and SQLite WAL version history work 100% offline with zero cloud accounts or Docker required.
- **Safety & Approval Gates:** AI proposals, version restores, destructive deletes, discovery imports, drift sync merges, and Terraform baselines always preview first and require explicit approval — `prompt2aws` never auto-commits AI output and never executes `terraform apply`.
- **BYOK Security:** Credentials are stored in the OS Keyring (`prompt2aws auth set`), environment variables, or server RAM-only sessions — never in `localStorage`, `.p2a.yaml`, or logs.

---

## Executable Cloud Architecture Capabilities

- **AWS Well-Architected 6-Pillar Review & Guardrails (`p2a-well-architected`):** Deterministic, offline evaluation across Operational Excellence, Security, Reliability, Performance Efficiency, Cost Optimization, and Sustainability (`ruleset_hash` attested), paired with real-time security & monthly budget guardrails (`prompt2aws review`, `prompt2aws guardrails`).
- **Bi-Directional Drift & IaC Verification (`p2a-drift`, `p2a-iac`):** Pure-Rust HCL static security validation and canonical `SourceGraph` normalization across **Terraform HCL**, **`terraform show -json`**, **CloudFormation**, and **CDK** templates — surfacing `stale_candidate` conflicts and approval-gated sync proposals (`prompt2aws iac`, `prompt2aws sync`).
- **Vision 2-Pass Architecture Extraction (`p2a-ai`):** Two-pass architecture diagram image extraction (Pass 1 structural container/service inventory -> Pass 2 typed connections & AWS scope validation), enforced by the same bounded self-healing loop and human Edit Gate preview before commit.
- **24+ Versioned MCP Tools (`prompt2aws-mcp`):** `stdio` JSON-RPC server (`x-p2a-schema-version = 1`) exposing document, catalog, export, Well-Architected review, guardrail, IaC verification, and drift comparison/sync tools with one-time HMAC approval tokens and `mcp-agent:<client>` audit tagging.
- **11/11 Zero-Backend WASM Playground (`p2a-wasm`):** All **14 Pure WASM Crates** compile cleanly to `wasm32-unknown-unknown` with zero Tokio, HTTP, SQLite, or OS dependencies.

---

## Architecture Overview

```mermaid
flowchart TB
    subgraph Entrypoints["Inbound Entrypoints (Thin Adapters)"]
        CLI["prompt2aws CLI"]
        WEB["Local Web Canvas<br/>(Axum + React Flow + Tailwind)"]
        MCP["prompt2aws-mcp<br/>(stdio JSON-RPC · 24+ Tools)"]
        WASM["p2a-wasm<br/>(11/11 Browser Playground)"]
        DESK["prompt2aws-desktop<br/>(Tauri v2 IPC Shell)"]
    end

    APP["p2a-application<br/>(Use Cases, CAS Concurrency, Policy & Approval Gates)"]
    PORTS["p2a-ports<br/>(Outbound Traits)"]

    subgraph Core["Pure Rust Domain Core (14 Pure WASM Crates)"]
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
        ADAPT["p2a-adapters<br/>(OpenAI/Anthropic/Gemini/Ollama/Bedrock/AWS Live/MiniStack)"]
        SQLITE["p2a-persistence<br/>(SQLite WAL + Version History)"]
        SEC["p2a-security<br/>(OS Keyring + DNS-Aware SSRF Policy)"]
    end

    CLI & WEB & MCP & WASM & DESK --> APP
    APP --> Core
    APP --> PORTS
    INFRA --> ADAPT & SQLITE & SEC
    INFRA -.wires.-> PORTS
```

**14 Pure WASM Crates (`wasm32-unknown-unknown` clean):** `p2a-schema`, `p2a-catalog`, `p2a-validator`, `p2a-layout`, `p2a-export` (`--no-default-features`), `p2a-iac`, `p2a-well-architected`, `p2a-drift`, `p2a-simulation`, `p2a-ports`, `p2a-security-core`, `p2a-ai`, `p2a-application`, `p2a-wasm`.

---

## 3-Minute Quickstart

### Prerequisites
- **Rust** 1.89+ (`cargo`, `rustc`)
- **Node.js** 20+ (only needed when rebuilding `frontend/web`)

### 1. CLI — Validate, Review, Drift-Check, Render & Estimate

```bash
# Validate a canonical .p2a.yaml architecture (schema + catalog + AWS scope + best practices)
cargo run -p prompt2aws-cli -- validate fixtures/schema/aws-workload-discovery.p2a.yaml

# Run 6-pillar AWS Well-Architected review & realtime guardrails
cargo run -p prompt2aws-cli -- review fixtures/schema/aws-workload-discovery.p2a.yaml --budget 300
cargo run -p prompt2aws-cli -- guardrails fixtures/schema/aws-workload-discovery.p2a.yaml --strict --budget 300

# Validate generated or existing Terraform HCL & compare drift against IaC
cargo run -p prompt2aws-cli -- terraform fixtures/schema/aws-workload-discovery.p2a.yaml
cargo run -p prompt2aws-cli -- iac validate path/to/terraform
cargo run -p prompt2aws-cli -- sync diff --diagram fixtures/schema/aws-workload-discovery.p2a.yaml --source path/to/terraform --kind terraform

# Render deterministic SVG (zero <foreignObject>), Draw.io (.drawio), or Mermaid (.mmd)
cargo run -p prompt2aws-cli -- render fixtures/schema/aws-workload-discovery.p2a.yaml \
  --format svg --out architecture.svg
cargo run -p prompt2aws-cli -- render fixtures/schema/aws-workload-discovery.p2a.yaml \
  --format drawio --out architecture.drawio

# Run offline AWS cost estimate & deterministic simulation
cargo run -p prompt2aws-cli -- price fixtures/schema/aws-workload-discovery.p2a.yaml
cargo run -p prompt2aws-cli -- simulate fixtures/schema/aws-workload-discovery.p2a.yaml --seed 42
```

### 2. Local Web Canvas — Interactive React Flow Workbench (Single Binary)

```bash
# Build frontend assets once
cd frontend/web && npm install && npm run build && cd ../..

# Launch local-only server (binds 127.0.0.1:47831 with ephemeral session token)
cargo run -p prompt2aws-server --features embed-web
```

Open `http://127.0.0.1:47831` in your browser to:
- Load built-in AWS samples, import `.p2a.yaml` / `.drawio`, extract diagrams with Vision 2-Pass, or generate architectures with AI.
- Pan, zoom, drag-and-drop nodes/containers (persisting manual pins to SQLite without mutating topology).
- Switch between **Canvas**, **Findings** (Well-Architected), **Drift**, **Terraform**, **Pricing**, **Simulation** (with bottleneck highlighting), and **Discovery** views.

### 3. Configure BYOK AI Keys Safely (OS Keyring)

```bash
# Store an API key in Windows Credential Manager / macOS Keychain / Linux Keyutils (masked input)
cargo run -p prompt2aws-cli -- auth set openai
cargo run -p prompt2aws-cli -- auth set gemini

# Check provider readiness (never prints keys)
cargo run -p prompt2aws-cli -- auth status

# Preview an AI architecture edit safely (--dry-run never modifies files)
cargo run -p prompt2aws-cli -- edit fixtures/schema/aws-workload-discovery.p2a.yaml \
  "Add ElastiCache Redis in private subnet for session caching" \
  --provider mock --dry-run
```

### 4. MCP Server — Connect Claude Desktop, Cursor, or Cline

```bash
cargo run -p prompt2aws-mcp
```

`prompt2aws-mcp` speaks newline-delimited JSON-RPC over `stdio` (24+ versioned tools), enforces response size ceilings and secret redaction, tags every audit record as `mcp-agent:<client>`, and requires one-time HMAC approval tokens for state-changing actions.

---

## Quality Gates & Verification

```bash
# Automated Hexagonal architecture & static security gates (10/10 Architecture Gates 2.0)
pwsh ./scripts/check-architecture-gates.ps1

# Rust format, strict clippy, full workspace tests
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo test --workspace --all-features

# Pure-core WASM compile bar (14 pure crates incl. p2a-security-core)
cargo check -p p2a-schema -p p2a-catalog -p p2a-validator -p p2a-layout -p p2a-application --target wasm32-unknown-unknown
cargo check -p p2a-export --no-default-features --target wasm32-unknown-unknown
cargo check -p p2a-iac -p p2a-well-architected -p p2a-drift -p p2a-simulation -p p2a-ports -p p2a-security-core -p p2a-ai -p p2a-wasm --target wasm32-unknown-unknown

# License & vulnerability audit
cargo deny check
cargo audit

# Frontend typecheck, Vitest suite, and production build
cd frontend/web && npm run typecheck && npm test && npm run build
```

---

## Documentation & Policies

- [CONTRIBUTING.md](CONTRIBUTING.md) — Development setup, crate boundaries, and PR checklist.
- [SECURITY.md](SECURITY.md) — Security architecture, local-first trust boundaries, and vulnerability reporting.
- [CHANGELOG.md](CHANGELOG.md) — Release and milestone history.

## License

Dual-licensed under **MIT** or **Apache-2.0** (see `Cargo.toml`).
