# Contributing to `prompt2aws`

Thank you for your interest in contributing to `prompt2aws`! Because this repository is a **Rust modular monolith following strict Hexagonal / Clean Architecture**, please review the architectural boundaries below before opening a pull request.

---

## 1. Crate Boundaries & Dependency Direction

Dependencies must only point **inward**:

```text
Apps (CLI / Server / MCP)  -->  p2a-application  -->  Pure Domain Core
Infrastructure / Outbound Adapters   -->  p2a-ports        -->  Pure Domain Core
```

- **13 Pure Core Crates (zero OS / network / Tokio / SQLite / keyring / `getrandom` dependencies):**
  `p2a-schema`, `p2a-catalog` (`default = []`; `zip` gated behind opt-in `archive`, enabled only in `p2a-adapters`), `p2a-validator`, `p2a-layout`, `p2a-export` (`--no-default-features`; deterministic embedded `Roboto-Regular.ttf` PNG default per `ADR-022`), `p2a-iac`, `p2a-well-architected`, `p2a-drift`, `p2a-simulation`, `p2a-ports`, `p2a-security-core`, `p2a-ai`, `p2a-application`.
- **Pure-Core Entropy, Clock & No Silent Fallbacks (`ADR-016`, `ADR-017`, `ADR-022`, `ADR-023`):** Never depend on `getrandom`, `Instant::now()`, or `SystemTime::now()` in pure core crates; inject randomness via `EntropySourcePort` (`OsEntropySource` hard-fails on CSPRNG unavailability) and time via `ClockPort`. Never add silent-downgrade default bodies to required `p2a-ports` methods (`write_iac_files_atomic`, `save_profile_with_clear`, `commit_atomic`, `delete_document_with_receipt_atomic`, `apply_history_cursor_transition_atomic`, `get_history_cursor`, `ProposalLifecyclePort`, `ProposalQueryPort`, `SessionByokStore`).
- **No runtime/SDK dependencies in domain core:** Never import `tokio`, `axum`, `rusqlite`, `reqwest`, `ureq`, `getrandom`, or `aws-sdk-*` in pure crates.
- **Single Composition Root & Narrow `AppServices` Facades:** Concrete adapters (`p2a-adapters`, `p2a-persistence`, `p2a-security`, `os-keyring`) are wired exclusively inside thin `p2a-infrastructure` (zero `ureq`/`reqwest`/`zip`/`p2a-catalog/archive`). Inbound apps (`apps/*`) must not depend directly on `p2a-adapters` and must call the 11 narrow `AppServices` domain facades (`document_commands()`, `document_queries()`, `page_commands()`, `version_history()`, `proposal_workflow()`, `ai_architect()`, `render_export()`, `governance_drift()`, `cloud_pricing()`, `auth_model()`, `workspace_policy()`) rather than accessing `pub(crate)` raw port fields (`.doc_reads`, `.doc_writes`, `.history_cursor`, `.versions`, `.run_store`, `.proposal_lifecycle`, `.proposal_queries`, `.audit`, `.policy`, `.approval_verifier`, `.secret_reader`, `.secret_writer`, `.workspace_lease`, `.entropy`). All mutating workflows acquire the single-owner `WorkspaceLeasePort` (`LOCK_BUSY` → HTTP `409 Conflict` / CLI exit `3`) exclusively at top-level application entrypoints; server `GET` handlers remain strictly read-only with zero direct filesystem I/O across `apps/prompt2aws-server/src/**`.
- **No `unwrap()`, `expect()`, `panic!()`, or `unsafe` in production code:** Enforced workspace-wide via `Cargo.toml` lints and `scripts/check-architecture-gates.ps1`.
- **No `localStorage` / `sessionStorage` in `frontend/web/src`:** Ephemeral session tokens and session BYOK keys live strictly in volatile server RAM while persistent model profile keys live in OS Keyring (`storage_mode` reported truthfully). Enforced by `npm run lint` (`frontend/web/scripts/lint.mjs` AST check).
- **No JS auto-layout:** `frontend/web` uses `@xyflow/react` purely as a viewport and interaction renderer over Rust `LayoutResult`. Do not introduce `dagre`, `elkjs`, or frontend coordinate calculation.

---

## 2. Local Development Workflow

### Rust (Windows GNU / Linux / macOS)

On Windows with `llvm-mingw`, dot-source the linker helper first:

```powershell
. .\scripts\windows-gnu-env.ps1
```

Run format, clippy, and workspace tests:

```bash
cargo fmt --all
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo test --workspace --all-features
```

### Frontend (`frontend/web`)

```bash
cd frontend/web
npm install
npm run typecheck
npm run lint
npm test
npm run build
```


---

## 3. Mandatory Pre-PR Checklist

Before submitting a PR, verify all gates pass cleanly:

- [ ] `scripts/check-architecture-gates.ps1` passes **11/11** Architecture Gates 4.0 (resolved 65-package pure-core allowlist across all 13 pure core crates, zero core clock/getrandom leaks, deterministic PNG font default, narrow `AppServices` facades, zero silent port defaults, server read-only `GET` & zero disk I/O, `<= 5` `too_many_arguments`, and cross-entrypoint/release truth parity) alongside `scripts/tests/check-architecture-gates.tests.ps1`.
- [ ] `cargo fmt --all -- --check` passes.
- [ ] `cargo clippy --workspace --all-targets --all-features -- -D warnings` passes with 0 warnings.
- [ ] `cargo test --workspace --all-features` passes with 0 failures.
- [ ] Pure-core feature isolation checks pass (`cargo check -p p2a-export --no-default-features` and `cargo check -p p2a-catalog --no-default-features`).
- [ ] `cargo deny check` and `cargo audit` pass (0 unapproved licenses, 0 CVEs).
- [ ] `cd frontend/web && npm run typecheck && npm run lint && npm test && npm run build` passes.
- [ ] Local Web Canvas browser E2E passes (`cd frontend/web && npm run test:e2e`).
- [ ] `scripts/generate-release-manifest.ps1 -CheckOnly` passes (DB `v8`, `44` MCP tools, reproducible catalog SHA-256).
- [ ] No secrets, `.env` files, local SQLite databases, or runtime caches are committed.
