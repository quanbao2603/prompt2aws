# prompt2aws

**Local-first, AWS-first semantic architecture workbench written in Rust.**

`prompt2aws` separates **semantic architecture topology** (which AI and humans edit) from **deterministic geometry & manual layout overrides** (computed strictly by Rust). One pure-Rust Hexagonal core powers **Local Web Canvas (React Flow + Tailwind)**, **CLI**, **MCP Server**, and **Desktop (Tauri v2)**.

![AWS Workload Architecture rendered by prompt2aws](docs/assets/aws-workload-demo.svg)

---

## Core Architectural Principles

- **Topology ≠ Layout:** AI only emits semantic `TopologyPatch` diffs (never coordinates, waypoints, or raw Draw.io XML). Drag-and-drop emits geometry-only `LayoutPatch` commands while keeping `topology_fingerprint` invariant.
- **Deterministic Rust Layout (`LAYOUT_ENGINE_VERSION = 2`) & Export:** Pure integer compound auto-layout and 4-direction/LCA smart orthogonal edge routing (`p2a-layout`) with bounded grapheme-safe edge label chips (`EdgeRoute.label_lines` / `label_rect`) matching Canvas and SVG geometry, exporting **SVG** (zero `<foreignObject>`, XML-escaped `<title>`/`<desc>`), **PNG** (`1x–4x`), **Draw.io (`mxfile` / `drawio-multipage`)**, **Mermaid**, and **Terraform / CloudFormation / CDK** previews.
- **Backward-Compatible Additive `Edge.description` (Q2):** Preserves `schema_version = 1`, `spec_revision = "1.2"`, `patch_version = 1`, and SQLite migration `v7` (backward-compatible with existing `v6` workspaces; adds `document_history_cursor` for logical parent-chain Undo/Redo). Optional `Edge.description` (bounded to `16 KiB`/edge, `256 KiB`/AI page, `1 MiB`/document) supports omitted / set / `null`-clear without discarding `layout_overrides`. Capability is advertised additively via `/api/v1/health` and MCP `initialize` (`capabilities.experimental.edge_description`).
- **Format Fidelity Honesty:** SVG and Draw.io (`<object p2a_description>`) preserve `Edge.description`; **Mermaid** and **PNG** are `Lossy` projections and emit `EXPORT_FIDELITY_EDGE_DESCRIPTION_OMITTED` warnings whenever edges carry descriptions.
- **Local-First & Offline-Capable:** Validation, compound layout, export, Well-Architected 6-pillar review, HCL static security checks, drift comparison, offline AWS cost estimation, bounded discrete-event simulation, and SQLite WAL version history work 100% offline with zero cloud accounts or Docker required.
- **Safety, Validation & Approval Gates:** Whole-document saves, imports, and page mutations enforce `DocumentLimits`, `ArchitectureValidator`, CAS (`expected_document_revision`), and semantic destructive replacement approval (`422` / `428`). AI proposals, version restores, destructive deletes, discovery imports, drift sync merges, Auto-Fix previews, and IaC writes always preview first and require explicit approval — `prompt2aws` never auto-commits AI output and never executes `terraform apply`.
- **BYOK Security & Connection-Bound SSRF Defense:** Persistent model profile credentials are stored in the OS Keyring (`prompt2aws auth set` or scoped `p2a.ai.model.<id>`) or environment variables, while Web/Desktop session BYOK keys live strictly in volatile RAM (`storage_mode` reported truthfully) — never in `localStorage`, `.p2a.yaml`, or logs. Outbound HTTP/AI/AWS/MiniStack/`icon_sync` paths pin validated DNS IPs directly at the socket resolver (eliminating DNS rebinding TOCTOU), `prompt2aws-server` rotates session tokens with a 5-minute grace window and wires `CancelOnDrop` into long operations (`catalog/sync`), and `frontend/web` enforces real TypeScript AST static lint (`npm run lint`).
- **Pure-Core Entropy, Single-Owner Lease & Drift Atomicity (`ADR-016`, `ADR-017`):** `p2a-security-core` has zero `getrandom` or predictable OS fallbacks; CSPRNG entropy enters through `EntropySourcePort` (`OsEntropySource` hard-fails if CSPRNG is unavailable), and `p2a-catalog` gates `zip` behind an optional `archive` feature. All mutating entrypoints (CLI, Web, MCP, Desktop) contend on a single non-blocking `WorkspaceLeasePort` (`LOCK_BUSY` → HTTP `409 Conflict` / CLI exit `3`), and `drift_sync` executes `pending_fs → fs_promoted → completed/rolled_back/recovery_required` with 3-way `prior_manifest` + target `files` SHA-256 verification and zero silent port downgrades.

---

## Executable Cloud Architecture Capabilities

- **AWS Well-Architected 6-Pillar Review & Guardrails (`p2a-well-architected` — 23 Rules):** Deterministic, offline evaluation across Operational Excellence, Security, Reliability, Performance Efficiency, Cost Optimization, and Sustainability (`ruleset_hash` attested), paired with real-time security & monthly budget guardrails (`prompt2aws review`, `prompt2aws guardrails`). Rules emit evidence-gated `Pass | Fail | Unknown | NotApplicable` statuses and capability-gated Auto-Fix previews (e.g., `SEC-SSM-SECURESTRING-KMS-001` recognizes default `alias/aws/ssm` KMS encryption; `SEC-SSM-RUNTIME-DECRYPT-001` emits `Unknown` without SDK call evidence and requires manual code remediation rather than IAM policy edits; `SEC-IAM-WILDCARD-001` narrows policies only when action/resource/principal evidence is explicit).
- **Bounded Serverless IaC & Bi-Directional Drift (`p2a-iac`, `p2a-drift`):** Pure-Rust HCL static security validation and canonical `SourceGraph` normalization across **Terraform HCL**, **`terraform show -json`**, **CloudFormation**, and **CDK** templates — surfacing `stale_candidate` conflicts and approval-gated sync proposals (`prompt2aws iac`, `prompt2aws sync`). Bounded serverless support covers EventBridge rules/targets, Lambda metric alarms, CloudWatch log groups, SSM `String`/`StringList` & Terraform `SecureString` (`sensitive = true` variable ref + `IAC_TF_SSM_SECURESTRING_STATE_RISK`), and `aws_lambda_permission` / `AWS::Lambda::Permission`. **CloudFormation `AWS::SSM::Parameter` creation of `SecureString` is explicitly unsupported** (`IAC_CFN_SECURESTRING_UNSUPPORTED`; never downgraded to `String`).
- **Semantic AI (`p2a-ai-prompt/8`) & Conservative Hygiene (`p2a-hygiene/1`):** Prompt contract `p2a-ai-prompt/8` separates concise display labels (`subtitle <= 24`, `edge.label <= 42` for safety guardrails like `No auto-merge` / `Manual review`) from rich `Edge.description` details, enforces evidence-backed Serverless Region boundaries without fabricating VPC/NAT resources, keeps entry triggers separate from downstream external sinks, enforces parallel CloudWatch observability fan-out (`Logs` vs native metric `Alarm` unless Metric Filter evidence exists), requires plural `IAM Roles` to match workloads, and ensures `Orchestrator` / `Collector` / `Agent` nodes preserve both evidence-read and write/output edges (`CloudWatch Logs`, `GitHub/Repo`). Vision 2-Pass extraction and text generation run through bounded self-healing (including a fallback-safe 1-round quality refinement pass for high-signal warnings) and conservative AI hygiene normalization, surfacing a redacted `NormalizationReport` before human approval; see [docs/ARCHITECTURE_GENERATION_WORKFLOW.md](docs/ARCHITECTURE_GENERATION_WORKFLOW.md) for the recommended `Import -> Terraform` + `AI Patch` workflow.
- **38 Versioned MCP Tools across 5 Toolsets (`prompt2aws-mcp`):** `stdio` JSON-RPC 2.0 server (`MCP 2025-03-26`, `x-p2a-schema-version = 1`, `x-p2a-result-version = 2`) exposing `core`, `lifecycle`, `ai`, `workbench`, and `eca` toolsets, **10 zero-mutation resource URI shapes**, **5 advisory prompts**, `capabilities.experimental.edge_description`, one-time HMAC approval tokens, and `mcp-agent:<client>` audit tagging.
- **25 Visible CLI Subcommands (`prompt2aws`):** Thin Clap CLI (`26` `Commands` enum variants including hidden internal `vision-score`) covering offline validation, layout metrics, exports, BYOK auth, AI generate/edit/ask, workspace DB docs & proposals, Well-Architected SARIF/Auto-Fix, IaC checks, and drift sync.
- **13 Pure Hexagonal Core Crates & Desktop Parity (`prompt2aws-desktop`, `ADR-016`, `ADR-018`):** All 13 domain/application core crates stay strictly free of OS, network, Tokio, SQLite, keyring, archive (`p2a-catalog` default features `[]`), and concrete adapter dependencies — sharing one deterministic Rust core across Local Web Canvas, CLI, MCP Server, and the in-process Tauri v2 Desktop host (full IPC parity for multi-page CRUD, `moveNodeParentAtomic`, atomic single-revision `duplicate`, DB `v7` logical `undo/redo`, volatile RAM session BYOK vs persistent keyring profiles, bounded polling `subscribeEvents`, and explicit `501 DESKTOP_IPC_UNSUPPORTED` for unsupported desktop routes).

---

## Architecture Overview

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
        ADAPT["p2a-adapters<br/>(OpenAI/Anthropic/Gemini/Ollama/Bedrock/AWS Live/MiniStack)"]
        SQLITE["p2a-persistence<br/>(SQLite WAL v7 + History Cursor + Lease)"]
        SEC["p2a-security<br/>(OS Keyring + OsEntropy + Pinned SSRF Policy)"]
    end

    CLI & WEB & MCP & DESKTOP --> APP
    APP --> Core
    APP --> PORTS
    INFRA --> ADAPT & SQLITE & SEC
    INFRA -.wires.-> PORTS
```

**13 Pure Core Crates (zero OS / network / Tokio / SQLite / keyring / `getrandom` dependencies):** `p2a-schema`, `p2a-catalog` (`default = []`; `zip` gated behind opt-in `archive` in outer crates), `p2a-validator`, `p2a-layout`, `p2a-export` (`--no-default-features`), `p2a-iac`, `p2a-well-architected`, `p2a-drift`, `p2a-simulation`, `p2a-ports`, `p2a-security-core`, `p2a-ai`, `p2a-application` (verified individually against a 54-package pure-core resolved allowlist).

---

## 3-Minute Quickstart

### Prerequisites
- **Rust** 1.89+ (`cargo`, `rustc`)
- **Node.js** 20+ (only needed when rebuilding `frontend/web` or running Playwright E2E)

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
- Load all **7 built-in sample templates** (`blank` plus 6 AWS examples including `Serverless Incident Remediation` / `serverless_incident_remediation`), import `.p2a.yaml` / `.drawio`, extract diagrams with Vision 2-Pass, or generate architectures with AI.
- Pan, zoom, drag-and-drop nodes/containers (persisting manual pins to SQLite without mutating topology), and inspect/edit `Edge.description` in the keyboard-accessible Properties Inspector.
- Review and approve/reject pending workspace proposals across all 5 proposal kinds in the **MCP Approval Inbox**.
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

### 4. MCP Server — Connect Claude Desktop, Cursor, Cline, or Antigravity

```bash
cargo run -p prompt2aws-mcp
```

`prompt2aws-mcp` speaks newline-delimited JSON-RPC 2.0 over `stdio` (**38 versioned tools** across `core`, `lifecycle`, `ai`, `workbench`, `eca`, **10 resource URI shapes**, **5 advisory prompts**), enforces response frame ceilings (`256 KiB` preview target / `512 KiB` hard cap) and secret redaction, tags every audit record as `mcp-agent:<client>`, and requires one-time HMAC approval tokens for state-changing actions. See [`integrations/mcp/README.md`](integrations/mcp/README.md) and [`integrations/mcp/SKILL.md`](integrations/mcp/SKILL.md).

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

## Documentation & Policies

- [CONTRIBUTING.md](CONTRIBUTING.md) — Development setup, crate boundaries, and PR checklist.
- [SECURITY.md](SECURITY.md) — Security architecture, local-first trust boundaries, and vulnerability reporting.
- [docs/RELEASE_SECURITY_AND_RECOVERY.md](docs/RELEASE_SECURITY_AND_RECOVERY.md) — Release manifest, CycloneDX SBOM (workspace + `src-tauri`), code signing status, and DB `v7` / drift recovery.
- [docs/ARCHITECTURE_GENERATION_WORKFLOW.md](docs/ARCHITECTURE_GENERATION_WORKFLOW.md) — Recommended `Import -> Terraform` + `AI Patch` workflow and 4-part prompt checklist (`p2a-ai-prompt/8`).
- [docs/DEPENDENCY_RISK_REGISTER.md](docs/DEPENDENCY_RISK_REGISTER.md) — RustSec advisory tracking, 54-package pure-core resolved audit, and duplicate dependency disposition.
- [CHANGELOG.md](CHANGELOG.md) — Release and milestone history.
- [integrations/mcp/README.md](integrations/mcp/README.md) — MCP `2025-03-26` client templates, CLI flags, and protocol contract.

## License

Dual-licensed under **MIT** or **Apache-2.0** (see `Cargo.toml`).
