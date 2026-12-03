# `prompt2aws` Compatibility Matrix, Ownership & Provenance Contract

- **Status:** Active normative contract (Refactor R0–R10)
- **Source of Truth:** [AGENTS.md](file:///d:/Project/prompt2aws/.agents/AGENTS.md), [schema-dsl-spec.md](file:///d:/Project/prompt2aws/documents/schema/schema-dsl-spec.md), [refactor.md](file:///d:/Project/prompt2aws/documents/plans/refactor.md)

---

## 1. Version & Compatibility Matrix

| Surface | Current Version | Backward Compatibility | Future Version Policy | Rollback / Recovery Strategy |
| :--- | :--- | :--- | :--- | :--- |
| **Canonical Schema** (`p2a-schema`) | `schema_version = 1`, `spec_revision = "1.2"` | Idempotent migration from `spec_revision = "1.1"` → `"1.2"` with `MigrationReport`; preserves `extensions` and `projections.drawio` opaque data | **Reject** (`UNSUPPORTED_FUTURE_VERSION` for `schema_version > 1`; `UNSUPPORTED_FUTURE_SPEC_REVISION` for unknown future spec revision) | Never mutates source file on error; caller retains pre-migration backup |
| **Catalog Schema** (`p2a-catalog`) | `catalog_schema = 1`, deterministic SHA-256 `content_hash` | Curated `rules.curated.yaml` overlays generated catalog; unknown services render with fallback rule | Reject mismatched `content_hash` or schema > 1 | Staged directory + atomic manifest swap; preserves previous active pointer for rollback |
| **Layout Engine** (`p2a-layout`) | `p2a-layout/1` (`layout_version = 1`) | Pure deterministic function of `(topology, layout_overrides, LayoutOptions)` | Version tagged in `LayoutResult` and `AssetProvenance` | `layout_overrides` untouched by auto-layout; Layout 2F changes isolated per PR |
| **Export / Import** (`p2a-export`) | `p2a-export/1` (SVG, PNG via opt-in `resvg`, Draw.io XML, Mermaid) | Draw.io round-trip restores `catalog_ref`, `NodeKind`, relative/absolute coords, opaque pages | Versioned `AssetProvenance` + `ExportFidelity` (`Full` / `Partial` / `Lossy`) | Atomic temp-write + backup/rename; original target preserved on failure |
| **SQLite Persistence** (`p2a-persistence`) | `CURRENT_DB_MIGRATION_VERSION = 1` (`schema_migrations` table with SHA-256 checksum) | Forward transactional migrations (`BEGIN IMMEDIATE`) with automatic pre-migration backup (`*.sqlite.bak-pre-v<N>`) | **Reject / Recovery Mode** (`PERSISTENCE_FUTURE_MIGRATION`) — never silently downgrades | Restore pre-migration backup; non-destructive version restore always appends a new revision |
| **Local HTTP / SSE API** (`prompt2aws-server`) | `/api/v1`, SSE `schema_version = 1` | Additive optional fields only within `v1`; breaking changes require `/api/v2` | Unknown API version returns `404` structured `ApiError` envelope | Stateless request handling; optimistic CAS on `expected_document_revision` |
| **MCP Server** (`prompt2aws-mcp`) | Protocol `2025-03-26`, `x-p2a-schema-version = 1` | Negotiates client protocol version during `initialize`; bounded/paginated/redacted tool outputs | Unsupported method returns JSON-RPC `-32601` | One-time `ApprovalToken` consumed strictly after validation and inside CAS |
| **Desktop IPC** (`prompt2aws-desktop`) | `DESKTOP_IPC_VERSION = 1` | Version-checked IPC request/response envelope | Rejects unknown IPC protocol version | In-process `p2a-application` call; zero TCP socket opened by default |
| **Terraform IaC** (`p2a-iac`) | `p2a-iac/1` | Offline deterministic HCL baseline (`providers.tf`, `variables.tf`, `main.tf`, `outputs.tf`) | Tagged in `IacProvenance` | Preview-only (`requires_approval = true`); **never** invokes `terraform apply/destroy` |
| **Pricing Engine** (`p2a-application`) | `p2a-pricing/1`, snapshot `2026-12-01` | Offline rate table with `currency = "USD"`, `ttl_days`, `confidence`, discrepancy reporting | Tagged in `PricingReport` | Out-of-document report; never mutates `.p2a.yaml` |
| **Simulation Engine** (`p2a-simulation`) | `p2a-simulation/1` | Seeded (`xorshift64`), bounded events/hops/traces, pure native/WASM deterministic | Tagged in `SimulationRun.metrics` | Stored out-of-document in `runtime_runs` with TTL retention |
| **WASM Bundle** (`p2a-wasm`) | `p2a-wasm/1` | Canonical normalized output equivalence with native `LayoutService`/`ExportArchitectureService` | `1 MiB` input budget, zero network default | Pure pure-crate subset only (no Tokio/SQLite/HTTP/OS/AWS SDK) |

---

## 2. Locked Architectural Decisions (R0)

| Decision | Resolution | Owner Crate / Module |
| :--- | :--- | :--- |
| **E1 — PNG Rasterizer (`resvg`)** | Approved as opt-in Cargo feature `png` (`default = []`). `resvg 0.45.x` is dual-licensed MIT/Apache-2.0 (`deny.toml` compliant); pure WASM builds use `--no-default-features` so `resvg`/`fontdb` never enter WASM. | `crates/p2a-export` (`feature = "png"`) |
| **IaC & Simulation Ownership** | Dedicated pure crates `p2a-iac` and `p2a-simulation` — never folded into `p2a-export`. | `crates/p2a-iac`, `crates/p2a-simulation` |
| **Canvas vs Draw.io Ownership** | Custom thin SVG Web Canvas (`frontend/web`) is the primary local editor (reads `LayoutResult`, emits `LayoutPatch`). Draw.io transport (`frontend/drawio-bridge`) handles iframe/`postMessage` only; Draw.io codec/fidelity lives in `p2a-export`; raw opaque XML contract lives in `p2a-schema`. | `frontend/web`, `p2a-export`, `p2a-schema` |
| **Approval, Token Security & Audit** | Approval policy evaluation lives in `p2a-application`/`p2a-ports`; cryptographic token signing, expiry & replay guard live in `p2a-security`; redacted audit persistence lives in `p2a-persistence` via `AuditLogPort`. | `p2a-application`, `p2a-security`, `p2a-persistence` |
| **Composition Root Rule** | Concrete outbound adapters (`p2a-adapters`, `SqliteRepository`, `EnvSecretStore`) are wired exclusively inside `p2a-infrastructure` and invoked from binary composition roots (`main.rs`). Inbound apps (`cli`, `server`, `mcp`, `desktop`, `wasm`) never depend directly on `p2a-adapters`. | `crates/p2a-infrastructure` |
| **Native vs WASM Parity** | Defined as **canonical normalized output equivalence** (`LayoutResult`, SVG, Draw.io XML, `SimulationRun`) for identical `(document, options, catalog)` — never JS/binary bundle byte identity. | `crates/p2a-wasm` |

---

## 3. Mandatory Artifact Provenance Fields

Every generated artifact (export, AI proposal, discovery preview, Terraform bundle, pricing report, simulation run, layout snapshot) carries:

- `schema_version` / `spec_revision` (via document contract)
- `document_id` and `document_revision`
- `topology_fingerprint` (and `full_fingerprint` where layout is included)
- `engine_version` / `exporter_version` / `generator_version`
- `catalog_content_hash` when catalog resolution is involved
- `actor` / source (`cli-user`, `web-user`, `canvas-user`, `ai-assistant`, `mcp-agent:<client>`, `system`)
- `fidelity` / terminal `status` (`Succeeded`, `LimitReached`, `Cancelled`, `TimedOut`, `RequiresApproval`, etc.)
- `created_at_epoch_secs` / `expires_at_epoch_secs` for runtime artifacts (`runtime_runs`, proposals, tokens)

---

## 4. Saved Verification Evidence

Reproducible command logs from the latest verification run are stored under [documents/evidence](file:///d:/Project/prompt2aws/documents/evidence).
