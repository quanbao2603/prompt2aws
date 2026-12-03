# prompt2aws

**Local-first, AWS-first semantic architecture workbench written in Rust.**

`prompt2aws` separates **semantic architecture topology** (which AI and humans edit) from **deterministic geometry & manual layout overrides** (computed strictly by Rust). One pure-Rust Hexagonal core powers five entrypoints: **CLI**, **Local Web Canvas (React Flow + Tailwind)**, **MCP Server**, **WASM Web Demo**, and **Desktop**.

![AWS Workload Architecture rendered by prompt2aws](docs/assets/aws-workload-demo.svg)

---

## Core Architectural Principles

- **Topology ≠ Layout:** AI only emits semantic `TopologyPatch` diffs (never coordinates, waypoints, or raw Draw.io XML). Drag-and-drop emits geometry-only `LayoutPatch` commands while keeping `topology_fingerprint` invariant.
- **Deterministic Rust Layout & Export:** Pure integer compound auto-layout and orthogonal obstacle-avoiding edge routing (`p2a-layout`) exporting crisp **SVG** (zero `<foreignObject>`), **PNG** (1x–4x), **Draw.io (`mxfile`)**, **Mermaid**, and **Terraform HCL** baseline previews.
- **Local-First & Offline-Capable:** Validation, compound layout, export, offline AWS cost estimation, bounded discrete-event simulation, and SQLite WAL version history work 100% offline with zero cloud accounts or Docker required.
- **Safety & Approval Gates:** AI proposals, version restores, destructive deletes, discovery imports, and Terraform baselines always preview first and require explicit approval — `prompt2aws` never auto-commits AI output and never executes `terraform apply`.
- **BYOK Security:** Credentials are stored in the OS Keyring (`prompt2aws auth set`), environment variables, or server RAM-only sessions — never in `localStorage`, `.p2a.yaml`, or logs.

---

## Architecture Overview

```mermaid
flowchart TB
    subgraph Entrypoints["Inbound Entrypoints (Thin Adapters)"]
        CLI["prompt2aws CLI"]
        WEB["Local Web Canvas<br/>(Axum + React Flow + Tailwind)"]
        MCP["prompt2aws-mcp<br/>(stdio JSON-RPC)"]
        WASM["p2a-wasm<br/>(Browser Core)"]
        DESK["prompt2aws-desktop<br/>(IPC Shell)"]
    end

    APP["p2a-application<br/>(Use Cases, CAS Concurrency, Policy & Approval Gates)"]
    PORTS["p2a-ports<br/>(Outbound Traits)"]

    subgraph Core["Pure Rust Domain Core (12 WASM-Clean Crates)"]
        SCHEMA["p2a-schema"]
        CATALOG["p2a-catalog"]
        VALID["p2a-validator"]
        LAYOUT["p2a-layout"]
        EXPORT["p2a-export"]
        AI["p2a-ai"]
        IAC["p2a-iac"]
        SIM["p2a-simulation"]
    end

    subgraph Infra["Infrastructure & Outbound Adapters"]
        INFRA["p2a-infrastructure<br/>(Composition Root)"]
        ADAPT["p2a-adapters<br/>(OpenAI/Gemini/Ollama/Bedrock/AWS Mock)"]
        SQLITE["p2a-persistence<br/>(SQLite WAL + Version History)"]
        SEC["p2a-security<br/>(OS Keyring + Redactor + SSRF Guard)"]
    end

    CLI & WEB & MCP & WASM & DESK --> APP
    APP --> Core
    APP --> PORTS
    INFRA --> ADAPT & SQLITE & SEC
    INFRA -.wires.-> PORTS
```

---

## 3-Minute Quickstart

### Prerequisites
- **Rust** 1.85+ (`cargo`, `rustc`)
- **Node.js** 20+ (only needed when rebuilding `frontend/web`)

### 1. CLI — Validate, Render SVG/PNG/Draw.io & Generate Terraform

```bash
# Validate a canonical .p2a.yaml architecture (schema + catalog + AWS scope + best practices)
cargo run -p prompt2aws-cli -- validate fixtures/schema/aws-workload-discovery.p2a.yaml

# Render deterministic SVG (zero <foreignObject>)
cargo run -p prompt2aws-cli -- render fixtures/schema/aws-workload-discovery.p2a.yaml \
  --format svg --out architecture.svg

# Export Draw.io (.drawio) or Mermaid (.mmd)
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
- Load built-in AWS samples, import `.p2a.yaml` / `.drawio`, or generate architectures with AI.
- Pan, zoom, drag-and-drop nodes/containers (persisting manual pins to SQLite without mutating topology).
- Switch between **Canvas**, **Terraform**, **Pricing**, **Simulation** (with bottleneck highlighting), and **Discovery** views.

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

`prompt2aws-mcp` speaks newline-delimited JSON-RPC over `stdio`, enforces response size ceilings and secret redaction, tags every audit record as `mcp-agent:<client>`, and requires one-time approval tokens for state-changing actions.

---

## Quality Gates & Verification

```bash
# Automated Hexagonal architecture & static security gates (6/6)
pwsh ./scripts/check-architecture-gates.ps1

# Rust format, strict clippy, full workspace tests
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo test --workspace --all-features

# Pure-core WASM compile bar (12 pure crates)
cargo check -p p2a-schema -p p2a-catalog -p p2a-validator -p p2a-layout -p p2a-application --target wasm32-unknown-unknown
cargo check -p p2a-export --no-default-features --target wasm32-unknown-unknown
cargo check -p p2a-iac -p p2a-simulation -p p2a-ports -p p2a-security --no-default-features -p p2a-ai -p p2a-wasm --target wasm32-unknown-unknown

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
