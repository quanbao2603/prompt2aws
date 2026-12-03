# ADR-009: Foundation Refactor (R0–R10) — Composition Root, Migration, CAS Locking, Signed Replay-Protected Approvals & Reproducible Evidence

- **Status:** Accepted & Verified (`2026-12-03`)
- **Related Plans:** [refactor.md](file:///d:/Project/prompt2aws/documents/plans/refactor.md), [phase-3-to-9-master-roadmap.md](file:///d:/Project/prompt2aws/documents/plans/phase-3-to-9-master-roadmap.md), [compatibility-matrix.md](file:///d:/Project/prompt2aws/documents/compatibility-matrix.md)

## Context

After initial implementation of Phases 3–9, a comprehensive architectural review (`refactor.md`) identified 11 foundational hardening workstreams (R0–R10) required before declaring production readiness:
1. Eliminating direct outbound adapter dependencies in `prompt2aws-cli` so all inbound apps wire strictly through `p2a-infrastructure`.
2. Automating Hexagonal dependency direction checks in CI and local gates.
3. Explicit `1.1 -> 1.2` schema migration reporting, future spec revision rejection, and structural `DocumentLimits`.
4. Cross-process single-writer lease locking, single-transaction atomic `restore_version`, `fsync` + backup/rollback atomic writes, Windows symlink/reparse checks, and `runtime_runs` retention purging.
5. Moving cryptographic approval token signing, expiry verification, and one-time replay protection cleanly into `p2a-security::ApprovalTokenGuard`, plus untrusted-context prompt injection sanitization.
6. Enforcing AI data-egress policy (`AiEgressPolicy`) and cumulative self-healing token budgets in `p2a-ai`.
7. Hardening local server token rotation/expiry/query-leak blocking/security headers and MCP protocol negotiation, pagination, cancellation, and graceful shutdown.
8. Adding IaC dependency cycle detection, HCL interpolation escaping tests, pricing provenance/discrepancy reporting, and cloud discovery throttling/AccessDenied/partial-failure contract tests.
9. Replacing unbacked textual PASS claims with reproducible command logs under `documents/evidence/`.

## Decisions

1. **Single Composition Root Wiring (`R2`):** Removed `p2a-adapters` from `apps/prompt2aws-cli/Cargo.toml`; centralized AI & Cloud adapter factories inside `p2a-infrastructure::wiring`. Enforced automatically by `scripts/check-architecture-gates.ps1` and `.github/workflows/ci.yml`.
2. **Non-Mutating Parse vs Explicit Migration (`R3`):** `parse_yaml`/`parse_json` validate `spec_revision <= "1.2"` and `DocumentLimits` without silently mutating `spec_revision`; `parse_yaml_with_report`/`parse_json_with_report` perform explicit `1.1 -> 1.2` migration with `MigrationReport`.
3. **Persistence Safety (`R4`):** Added `WorkspaceWriteLock` (exclusive lease file with stale-lock recovery), atomic `BEGIN IMMEDIATE` `restore_version`, `verify_integrity()`, `create_backup()`, `purge_expired_runs()`, and `sync_all()` + backup/rollback in `WorkspaceProjectStore`.
4. **Security Ownership (`R5`):** `p2a-security::ApprovalTokenGuard` owns pure RFC-2104 HMAC-SHA256 signing, constant-time signature checks, and one-time nonce replay prevention (WASM-clean), wired via `RuntimeWiring::token_guard` into MCP and Server.
5. **Evidence Truthfulness (`R0`/`R10`):** Every verification gate command and output is captured in `documents/evidence/01-*.log` through `08-*.log` and bound into `documents/release-manifest-v1.0.json`.

## Verification Evidence

- [01-architecture-gates.log](file:///d:/Project/prompt2aws/documents/evidence/01-architecture-gates.log) — 6/6 PASS
- [02-cargo-fmt.log](file:///d:/Project/prompt2aws/documents/evidence/02-cargo-fmt.log) — PASS
- [03-cargo-clippy.log](file:///d:/Project/prompt2aws/documents/evidence/03-cargo-clippy.log) — 0 warnings (`-D warnings`)
- [04-cargo-test.log](file:///d:/Project/prompt2aws/documents/evidence/04-cargo-test.log) — **93/93 Rust tests PASS**
- [05-wasm-pure-core.log](file:///d:/Project/prompt2aws/documents/evidence/05-wasm-pure-core.log) — 12/12 pure crates PASS + `p2a_wasm.wasm` `2,361,304` bytes
- [06-cargo-audit.log](file:///d:/Project/prompt2aws/documents/evidence/06-cargo-audit.log) — 0 vulnerabilities
- [07-cargo-deny.log](file:///d:/Project/prompt2aws/documents/evidence/07-cargo-deny.log) — advisories/bans/licenses/sources ok
- [08-frontend-web.log](file:///d:/Project/prompt2aws/documents/evidence/08-frontend-web.log) — typecheck + 2/2 Vitest + Vite build PASS
