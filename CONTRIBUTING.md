# Contributing to `prompt2aws`

Thank you for your interest in contributing to `prompt2aws`! Because this repository is a **Rust modular monolith following strict Hexagonal / Clean Architecture**, please review the architectural boundaries below before opening a pull request.

---

## 1. Crate Boundaries & Dependency Direction

Dependencies must only point **inward**:

```text
Apps (CLI / Server / MCP / Desktop)  -->  p2a-application  -->  Pure Domain Core
Infrastructure / Outbound Adapters   -->  p2a-ports        -->  Pure Domain Core
```

- **13 Pure Core Crates (zero OS / network / Tokio / SQLite / keyring / `getrandom` dependencies):**
  `p2a-schema`, `p2a-catalog` (`default = []`; `zip` gated behind opt-in `archive`), `p2a-validator`, `p2a-layout`, `p2a-export` (`--no-default-features`), `p2a-iac`, `p2a-well-architected`, `p2a-drift`, `p2a-simulation`, `p2a-ports`, `p2a-security-core`, `p2a-ai`, `p2a-application`.
- **Pure-Core Entropy & No Silent Fallbacks (`ADR-016`, `ADR-017`):** Never depend on `getrandom` or OS RNG in pure core crates; inject randomness via `EntropySourcePort` (`OsEntropySource` hard-fails on CSPRNG unavailability). Never add silent-downgrade default bodies to required `p2a-ports` methods (`write_iac_files_atomic`, `save_profile_with_clear`, `commit_document_change_with_cas_v6`, `delete_document_with_receipt_atomic`, `apply_history_cursor_transition_atomic`, `get_history_cursor`, `RuntimeRunRepository` v6 methods).
- **No runtime/SDK dependencies in domain core:** Never import `tokio`, `axum`, `rusqlite`, `reqwest`, `ureq`, `getrandom`, or `aws-sdk-*` in pure crates.
- **Single Composition Root & Narrow `AppServices` Facades:** Concrete adapters (`p2a-adapters`, `p2a-persistence`, `p2a-security`, `os-keyring`) are wired exclusively inside `p2a-infrastructure`. Inbound apps (`apps/*`) must not depend directly on `p2a-adapters` and must call narrow `AppServices` use-case facades rather than accessing raw port fields (`.docs`, `.versions`, `.audit`, `.policy`, `.approval_verifier`, `.secret_store`, `.workspace_lease`, `.entropy`). All mutating workflows acquire the single-owner `WorkspaceLeasePort` (`LOCK_BUSY` → HTTP `409 Conflict` / CLI exit `3`) exclusively at top-level application entrypoints.
- **No `unwrap()`, `expect()`, `panic!()`, or `unsafe` in production code:** Enforced workspace-wide (including `src-tauri`) via `Cargo.toml` lints and `scripts/check-architecture-gates.ps1`.
- **No `localStorage` / `sessionStorage` or unmapped Tauri routes in `frontend/web/src`:** Ephemeral session tokens and session BYOK keys live strictly in volatile RAM while persistent model profile keys live in OS Keyring (`storage_mode` reported truthfully). Enforced by `npm run lint` (`frontend/web/scripts/lint.mjs` AST check) and `tauriParity.test.ts` (every frontend route maps to a registered `#[tauri::command]` or throws typed `501 DESKTOP_IPC_UNSUPPORTED`, `ADR-018`).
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

> **Note for Tauri Desktop checks:** Always run `npm run build` in `frontend/web` before running `cargo check`, `cargo clippy`, or `cargo test` on `apps/prompt2aws-desktop/src-tauri/Cargo.toml`, because `tauri.conf.json` embeds `frontend/web/dist`.

---

## 3. Mandatory Pre-PR Checklist

Before submitting a PR, verify all gates pass cleanly:

- [ ] `scripts/check-architecture-gates.ps1` passes **11/11** Architecture Gates 3.0 (resolved 54-package pure-core allowlist across all 13 pure core crates, narrow `AppServices` boundary, zero silent port defaults, and cross-entrypoint/release truth parity).
- [ ] `cargo fmt --all -- --check` passes.
- [ ] `cargo clippy --workspace --all-targets --all-features -- -D warnings` passes with 0 warnings.
- [ ] `cargo test --workspace --all-features` passes with 0 failures.
- [ ] Pure-core feature isolation checks pass (`cargo check -p p2a-export --no-default-features` and `cargo check -p p2a-catalog --no-default-features`).
- [ ] `cargo deny check` and `cargo audit` pass (0 unapproved licenses, 0 CVEs).
- [ ] `cd frontend/web && npm run typecheck && npm run lint && npm test && npm run build` passes.
- [ ] Native Tauri boundary checks pass after `frontend/web` build (`cargo check`, `cargo clippy --all-targets -- -D warnings`, and `cargo test` on `apps/prompt2aws-desktop/src-tauri/Cargo.toml`).
- [ ] `scripts/generate-release-manifest.ps1 -CheckOnly` passes (DB `v7`, `38` MCP tools, reproducible catalog SHA-256).
- [ ] No secrets, `.env` files, local SQLite databases, or runtime caches are committed.
