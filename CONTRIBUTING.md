# Contributing to `prompt2aws`

Thank you for your interest in contributing to `prompt2aws`! Because this repository is a **Rust modular monolith following strict Hexagonal / Clean Architecture**, please review the architectural boundaries below before opening a pull request.

---

## 1. Crate Boundaries & Dependency Direction

Dependencies must only point **inward**:

```text
Apps (CLI / Server / MCP / Desktop)  -->  p2a-application  -->  Pure Domain Core
Infrastructure / Outbound Adapters   -->  p2a-ports        -->  Pure Domain Core
```

- **13 Pure Core Crates (zero OS / network / Tokio / SQLite / keyring dependencies):**
  `p2a-schema`, `p2a-catalog`, `p2a-validator`, `p2a-layout`, `p2a-export` (`--no-default-features`), `p2a-iac`, `p2a-well-architected`, `p2a-drift`, `p2a-simulation`, `p2a-ports`, `p2a-security-core`, `p2a-ai`, `p2a-application`.
- **No runtime/SDK dependencies in domain core:** Never import `tokio`, `axum`, `rusqlite`, `reqwest`, `ureq`, or `aws-sdk-*` in pure crates.
- **Single composition root:** Concrete adapters (`p2a-adapters`, `p2a-persistence`, `os-keyring`) are wired exclusively inside `p2a-infrastructure`. Inbound apps (`apps/*`) must not depend directly on `p2a-adapters`.
- **No `unwrap()`, `expect()`, `panic!()`, or `unsafe` in production code:** Enforced workspace-wide via `Cargo.toml` lints and `scripts/check-architecture-gates.ps1`.
- **No `localStorage` / `sessionStorage` in `frontend/web/src`:** Ephemeral session tokens and BYOK keys live strictly in volatile memory or OS Keyring.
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
npm test
npm run build
```

---

## 3. Mandatory Pre-PR Checklist

Before submitting a PR, verify all gates pass cleanly:

- [ ] `scripts/check-architecture-gates.ps1` passes **10/10** Architecture Gates (including pure-core isolation across all 13 pure core crates).
- [ ] `cargo fmt --all -- --check` passes.
- [ ] `cargo clippy --workspace --all-targets --all-features -- -D warnings` passes with 0 warnings.
- [ ] `cargo test --workspace --all-features` passes with 0 failures.
- [ ] Pure-core feature isolation check passes (`cargo check -p p2a-export --no-default-features`).
- [ ] `cargo deny check` and `cargo audit` pass (0 unapproved licenses, 0 CVEs).
- [ ] `cd frontend/web && npm run typecheck && npm test && npm run build` passes.
- [ ] No secrets, `.env` files, local SQLite databases, or runtime caches are committed.
