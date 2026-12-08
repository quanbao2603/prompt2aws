# prompt2aws

**Local-first, AWS-first semantic architecture workbench written in Rust.**

`prompt2aws` separates **semantic architecture topology** (which AI and humans edit) from **deterministic geometry & manual layout overrides** (computed strictly by Rust). One pure-Rust Hexagonal core powers **Local Web Canvas (React Flow + Tailwind)**, **CLI**, **MCP Server**, **Desktop (Tauri v2)**, and a zero-backend **WebAssembly Playground**.

![AWS Workload Architecture rendered by prompt2aws](docs/assets/aws-workload-demo.svg)

---

## Core Architectural Principles

- **Topology ≠ Layout:** AI only emits semantic `TopologyPatch` diffs (never coordinates, waypoints, or raw Draw.io XML). Drag-and-drop emits geometry-only `LayoutPatch` commands while keeping `topology_fingerprint` invariant.
- **Deterministic Rust Layout (`LAYOUT_ENGINE_VERSION = 2`) & Export:** Pure integer compound auto-layout and 4-direction/LCA smart orthogonal edge routing (`p2a-layout`) with bounded grapheme-safe edge label chips (`EdgeRoute.label_lines` / `label_rect`) matching Canvas and SVG geometry, exporting **SVG** (zero `<foreignObject>`, XML-escaped `<title>`/`<desc>`), **PNG** (`1x–4x`), **Draw.io (`mxfile` / `drawio-multipage`)**, **Mermaid**, and **Terraform / CloudFormation / CDK** previews.
- **Backward-Compatible Additive `Edge.description` (Q2):** Preserves `schema_version = 1`, `spec_revision = "1.2"`, `patch_version = 1`, and SQLite migration `v6`. Optional `Edge.description` (bounded to `16 KiB`/edge, `256 KiB`/AI page, `1 MiB`/document) supports omitted / set / `null`-clear without discarding `layout_overrides`. Capability is advertised additively via `/api/v1/health`, MCP `initialize` (`capabilities.experimental.edge_description`), and `p2a-wasm` (`wasm_capabilities`).
- **Format Fidelity Honesty:** SVG and Draw.io (`<object p2a_description>`) preserve `Edge.description`; **Mermaid** and **PNG** are `Lossy` projections and emit `EXPORT_FIDELITY_EDGE_DESCRIPTION_OMITTED` warnings whenever edges carry descriptions.
- **Local-First & Offline-Capable:** Validation, compound layout, export, Well-Architected 6-pillar review, HCL static security checks, drift comparison, offline AWS cost estimation, bounded discrete-event simulation, and SQLite WAL version history work 100% offline with zero cloud accounts or Docker required.
- **Safety & Approval Gates:** AI proposals, version restores, destructive deletes, discovery imports, drift sync merges, Auto-Fix previews, and IaC writes always preview first and require explicit approval — `prompt2aws` never auto-commits AI output and never executes `terraform apply`.
- **BYOK Security:** Credentials are stored in the OS Keyring (`prompt2aws auth set`), environment variables, or server RAM-only sessions — never in `localStorage`, `.p2a.yaml`, or logs.

---

## Executable Cloud Architecture Capabilities

- **AWS Well-Architected 6-Pillar Review & Guardrails (`p2a-well-architected` — 23 Rules):** Deterministic, offline evaluation across Operational Excellence, Security, Reliability, Performance Efficiency, Cost Optimization, and Sustainability (`ruleset_hash` attested), paired with real-time security & monthly budget guardrails (`prompt2aws review`, `prompt2aws guardrails`). Rules emit evidence-gated `Pass | Fail | Unknown | NotApplicable` statuses and capability-gated Auto-Fix previews (e.g., `SEC-SSM-SECURESTRING-KMS-001` recognizes default `alias/aws/ssm` KMS encryption; `SEC-SSM-RUNTIME-DECRYPT-001` emits `Unknown` without SDK call evidence and requires manual code remediation rather than IAM policy edits; `SEC-IAM-WILDCARD-001` narrows policies only when action/resource/principal evidence is explicit).
- **Bounded Serverless IaC & Bi-Directional Drift (`p2a-iac`, `p2a-drift`):** Pure-Rust HCL static security validation and canonical `SourceGraph` normalization across **Terraform HCL**, **`terraform show -json`**, **CloudFormation**, and **CDK** templates — surfacing `stale_candidate` conflicts and approval-gated sync proposals (`prompt2aws iac`, `prompt2aws sync`). Bounded serverless support covers EventBridge rules/targets, Lambda metric alarms, CloudWatch log groups, SSM `String`/`StringList` & Terraform `SecureString` (`sensitive = true` variable ref + `IAC_TF_SSM_SECURESTRING_STATE_RISK`), and `aws_lambda_permission` / `AWS::Lambda::Permission`. **CloudFormation `AWS::SSM::Parameter` creation of `SecureString` is explicitly unsupported** (`IAC_CFN_SECURESTRING_UNSUPPORTED`; never downgraded to `String`).
- **Semantic AI (`p2a-ai-prompt/6`) & Conservative Hygiene (`p2a-hygiene/1`):** Prompt contract `p2a-ai-prompt/6` separates concise display labels from rich `Edge.description` details and enforces evidence-backed Serverless Region boundaries without fabricating VPC/NAT resources. Vision 2-Pass extraction and text generation run through bounded self-healing and conservative AI hygiene normalization, surfacing a redacted `NormalizationReport` before human approval.
- **38 Versioned MCP Tools across 5 Toolsets (`prompt2aws-mcp`):** `stdio` JSON-RPC 2.0 server (`MCP 2025-03-26`, `x-p2a-schema-version = 1`, `x-p2a-result-version = 2`) exposing `core`, `lifecycle`, `ai`, `workbench`, and `eca` toolsets, **10 zero-mutation resource URI shapes**, **5 advisory prompts**, `capabilities.experimental.edge_description`, one-time HMAC approval tokens, and `mcp-agent:<client>` audit tagging.
- **25 Visible CLI Subcommands (`prompt2aws`):** Thin Clap CLI (`26` `Commands` enum variants including hidden internal `vision-score`) covering offline validation, layout metrics, exports, BYOK auth, AI generate/edit/ask, workspace DB docs & proposals, Well-Architected SARIF/Auto-Fix, IaC checks, and drift sync.
- **14 Pure WASM Crates & Zero-Backend Playground (`p2a-wasm`, `frontend/wasm-demo`):** `crates/p2a-wasm` exposes **14** `#[wasm_bindgen]` entrypoints (13 core functions — `wasm_validate_yaml`, `wasm_layout_yaml`, `wasm_export_yaml`, `wasm_generate_terraform`, `wasm_generate_iac`, `wasm_preview_finding_autofix`, `wasm_estimate_cost`, `wasm_simulate_yaml`, `wasm_review_yaml`, `wasm_validate_iac`, `wasm_validate_hcl`, `wasm_compare_iac`, `wasm_sample_yaml` — plus additive `wasm_capabilities`) driving the offline browser playground across **7** canonical AWS samples (including `serverless_incident_remediation`), Rust-backed `#page-select` multi-page switching, a keyboard/touch-accessible `Edge.description` Inspector, zero backend, and zero browser storage.

---

## Architecture Overview

```mermaid
flowchart TB
    subgraph Entrypoints["Inbound Entrypoints (Thin Adapters)"]
        CLI["prompt2aws CLI<br/>(25 visible subcommands)"]
        WEB["Local Web Canvas<br/>(Axum + React Flow + Tailwind)"]
        MCP["prompt2aws-mcp<br/>(stdio JSON-RPC · 38 Tools / 5 Toolsets)"]
        WASM["p2a-wasm + wasm-demo<br/>(Zero-Backend Browser Core)"]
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
        SQLITE["p2a-persistence<br/>(SQLite WAL v6 + Version History)"]
        SEC["p2a-security<br/>(OS Keyring + DNS-Aware SSRF Policy)"]
    end

    CLI & WEB & MCP --> APP
    WASM --> APP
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
- **Node.js** 20+ (only needed when rebuilding `frontend/web` or running Playwright E2E)
- **`wasm-pack`** (required when rebuilding `frontend/wasm-demo/pkg/` browser WASM + JS glue)

### 1. CLI — Validate, Review, Drift-Check, Render & Estimate

```bash
# Validate a canonical .p2a.yaml architecture (schema + catalog + AWS scope + best practices)
cargo run -p prompt2aws-cli -- validate fixtures/schema/aws-workload-discovery.p2a.yaml
cargo run -p prompt2aws-cli -- validate fixtures/schema/serverless_incident_remediation.p2a.yaml

# Run 6-pillar AWS Well-Architected review (23 rules) & realtime guardrails
cargo run -p prompt2aws-cli -- review fixtures/schema/aws-workload-discovery.p2a.yaml --budget 300
cargo run -p prompt2aws-cli -- guardrails fixtures/schema/aws-workload-discovery.p2a.yaml --strict --budget 300

# Generate Terraform / CloudFormation / CDK preview, validate HCL offline & compare drift
cargo run -p prompt2aws-cli -- terraform fixtures/schema/aws-workload-discovery.p2a.yaml
cargo run -p prompt2aws-cli -- iac validate path/to/terraform
cargo run -p prompt2aws-cli -- sync diff --diagram fixtures/schema/aws-workload-discovery.p2a.yaml --source path/to/terraform --kind terraform

# Render deterministic SVG (zero <foreignObject>), Draw.io (.drawio), or Mermaid (.mmd)
cargo run -p prompt2aws-cli -- render fixtures/schema/aws-workload-discovery.p2a.yaml \
  --format svg --out architecture.svg
cargo run -p prompt2aws-cli -- render fixtures/schema/aws-workload-discovery.p2a.yaml \
  --format drawio --out architecture.drawio

# Run offline AWS cost estimate, deterministic simulation & read-only environment diagnostics
cargo run -p prompt2aws-cli -- price fixtures/schema/aws-workload-discovery.p2a.yaml
cargo run -p prompt2aws-cli -- simulate fixtures/schema/aws-workload-discovery.p2a.yaml --seed 42
cargo run -p prompt2aws-cli -- doctor --json
```

**Visible CLI Subcommands (25):** `validate`, `layout`, `fingerprint`, `format`, `export-json-schema`, `auth`, `icons`, `render`, `import`, `generate`, `edit`, `ask`, `models`, `discover`, `terraform`, `price`, `simulate`, `review`, `guardrails`, `iac`, `sync`, `proposals`, `init`, `docs` (alias `workspace`), `doctor`.

### 2. Local Web Canvas — Interactive React Flow Workbench (Single Binary)

```bash
# Build frontend assets once
cd frontend/web && npm install && npm run build && cd ../..

# Launch local-only server (binds 127.0.0.1:47831 with ephemeral session token)
cargo run -p prompt2aws-server --features embed-web
```

Open `http://127.0.0.1:47831` in your browser to:
- Load built-in AWS samples (including `Serverless Incident Remediation`), import `.p2a.yaml` / `.drawio`, extract diagrams with Vision 2-Pass, or generate architectures with AI.
- Pan, zoom, drag-and-drop nodes/containers (persisting manual pins to SQLite without mutating topology), and inspect/edit `Edge.description` in the keyboard-accessible Properties Inspector.
- Review and approve/reject pending workspace proposals across all 5 proposal kinds in the **MCP Approval Inbox**.
- Switch between **Canvas**, **Findings** (Well-Architected), **Drift**, **Terraform**, **Pricing**, **Simulation** (with bottleneck highlighting), and **Discovery** views.

### 3. Zero-Backend WASM Playground (`frontend/wasm-demo`)

```bash
# Requires wasm-pack installed on PATH
wasm-pack build crates/p2a-wasm --target web --release --out-dir ../../frontend/wasm-demo/pkg
```

Serve `frontend/wasm-demo/` over any local static HTTP server (never `file://`) to run validation, `#page-select` multi-page layout/SVG/Draw.io/Mermaid export, safe `textContent` `Edge.description` inspection (`edge_inspector.js`), IaC/HCL checks, Well-Architected review, drift comparison, offline pricing, and discrete-event simulation across 7 canonical AWS samples 100% inside the browser (covered by `frontend/web/e2e/wasm_demo.spec.ts`).

### 4. Configure BYOK AI Keys Safely (OS Keyring)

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

### 5. MCP Server — Connect Claude Desktop, Cursor, Cline, or Antigravity

```bash
cargo run -p prompt2aws-mcp
```

`prompt2aws-mcp` speaks newline-delimited JSON-RPC 2.0 over `stdio` (**38 versioned tools** across `core`, `lifecycle`, `ai`, `workbench`, `eca`, **10 resource URI shapes**, **5 advisory prompts**), enforces response frame ceilings (`256 KiB` preview target / `512 KiB` hard cap) and secret redaction, tags every audit record as `mcp-agent:<client>`, and requires one-time HMAC approval tokens for state-changing actions. See [`integrations/mcp/README.md`](integrations/mcp/README.md) and [`integrations/mcp/SKILL.md`](integrations/mcp/SKILL.md).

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

# Frontend typecheck, Vitest suite, production build & bundle budget gate
cd frontend/web && npm run typecheck && npm exec -- vitest run --maxWorkers=1 && npm run build && node scripts/check-bundle-budget.mjs
```

---

## Documentation & Policies

- [CONTRIBUTING.md](CONTRIBUTING.md) — Development setup, crate boundaries, and PR checklist.
- [SECURITY.md](SECURITY.md) — Security architecture, local-first trust boundaries, and vulnerability reporting.
- [CHANGELOG.md](CHANGELOG.md) — Release and milestone history.
- [integrations/mcp/README.md](integrations/mcp/README.md) — MCP `2025-03-26` client templates, CLI flags, and protocol contract.

## License

Dual-licensed under **MIT** or **Apache-2.0** (see `Cargo.toml`).
