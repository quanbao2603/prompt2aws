# Changelog

All notable changes to `prompt2aws` are documented in this file.

## [Unreleased] — Pre-1.0 Production Readiness

### Post-5-Sprint Production Hardening (Sprints 0–6)
- **Verification Evidence & Bundle Budget:** Added reproducible 10-gate evidence runner (`scripts/run-verification-evidence.ps1` → `artifacts/verification/<date>/manifest.json`), code-split Vite chunks (`index.js` 17.32 KiB gzip, lazy `WorkbenchViews` 4.07 KiB gzip) with automated CI budget gate (`frontend/web/scripts/check-bundle-budget.mjs`), accessibility (`:focus-visible`, `prefers-reduced-motion`, offline/retry banners), and real Playwright Chrome E2E (`frontend/web/e2e/canvas.spec.ts`) wired into `.github/workflows/ci.yml`.
- **Persistence, Concurrency & Security Hardening:** Added SQLite backup/corruption recovery & future-migration rejection tests, Windows `mklink /J` junction/symlink escape tests, concurrent two-writer (Web + MCP) CAS conflict tests, SSE disconnect/error-envelope tests, and 8-field `ApprovalTokenGuard` binding tests.
- **MCP, AWS Operational Safety & Dependency Risk Register:** Added MCP protocol replay fixture (`fixtures/mcp/protocol-replay.jsonl`), AWS endpoint SSRF/redirect blocking + re-discovery pin preservation tests, least-privilege IAM policy (`examples/aws-readonly-policy.json`), manual AWS ReadOnly sandbox harness (`scripts/verify-aws-sandbox-readonly.ps1` — status: `automated-wire-verified-manual-sandbox-pending`), Dependency Risk Register (`docs/DEPENDENCY_RISK_REGISTER.md`), Release Security & Recovery Guide (`docs/RELEASE_SECURITY_AND_RECOVERY.md`), upgraded direct workspace `base64` to `0.23`, and added post-build binary/WASM/Tauri/SBOM/checksum verification + dynamic signing (`unsigned-preview` vs `signed-production`) in `.github/workflows/release.yml`.
- **Compatibility, Fuzzing & Scale Budget:** Added schema `1.1 → 1.2` + future-version rejection tests, YAML/JSON & Draw.io XML/XXE fuzz resilience tests, and 120-node determinism + 1,000-node ceiling budget tests in `p2a-layout`.

### Sprint 5 — Layout 2F.2/2F.3, WASM Playground, Tauri v2 Desktop & Release Pipeline (Track T5)
- **Layout `2F.2` & `2F.3` (`p2a-layout`):** Implemented minimum-edge-span rank tightening (`rank.rs`) and 4-bias Brandes–Köpf cross-axis balancing (`place.rs`) in pure integer math; reduced Golden #1 crossings `18 → 12` (-33.3%) and bends `66 → 60`, Golden #2 crossings `2 → 0` (-100%), bends `10 → 6`, and edge length `888 → 736` while keeping `0/7` hard violations and byte determinism.
- **Zero-Backend WASM Playground (`p2a-wasm`, `frontend/wasm-demo`):** Built interactive offline browser playground supporting 3 Golden AWS Fixtures, custom `.p2a.yaml`, SVG pan/zoom, Draw.io/Mermaid/Terraform/Pricing/Simulation tabs, and `.svg`/`.drawio`/`.tf` downloads (`p2a_wasm.wasm` release: `586.17 KiB` gzipped), plus `scripts/build-wasm-demo.ps1` and `.github/workflows/pages.yml`.
- **Tauri v2 Desktop Shell & Release Pipeline:** Added `apps/prompt2aws-desktop/src-tauri/` (`#[tauri::command]` wrappers over `DesktopIpcBridge`), `capabilities/default.json`, `icons/icon.svg`, automatic `window.__TAURI_INTERNALS__` detection in `frontend/web/src/api/client.ts`, and `.github/workflows/release.yml` (Windows/Linux/macOS binaries + Tauri installers + WASM demo + `SHA256SUMS.txt` + CycloneDX SBOM + `release-manifest-v1.0.json`).

### Sprint 4 — AWS Live Discovery, CloudWatch Logs, Online Pricing & MiniStack (Track T4)
- **Opt-In `aws-live` Adapters (`p2a-adapters`, `p2a-ports`, `p2a-infrastructure`, `prompt2aws-cli`):**
  - Added pure-Rust AWS SigV4 signing (`sigv4.rs`) and `AwsLiveDiscoveryAdapter`, `AwsLiveLogsAdapter`, and `AwsOnlinePricingAdapter` (`CloudPricingPort`) behind feature flag `aws-live` (`default = []`, WASM-clean).
  - Supports multi-page pagination with `MAX_DISCOVERED_RESOURCES` truncation, RouteTable Public/Private Subnet classification, ELBv2 TargetHealth & Lambda EventSourceMapping edge inference, per-service `AccessDenied` partial failure isolation, bounded `ThrottlingException` retry backoff, and mandatory log secret redaction.
  - Added `prompt2aws discover --target aws --profile <name>`, `docker/docker-compose.ministack.yml`, `scripts/verify-ministack-live.ps1`, and full loopback HTTP wire tests (`aws_live_wire_tests.rs`).

### Sprint 3 — MCP Server 15 Tools, SQLite Approval Bridge & `stdio` E2E (Track T3)
- **Expanded MCP Tool Catalog (`prompt2aws-mcp`):** Added 6 Workbench & Creation tools (`p2a_create_document`, `p2a_generate_terraform`, `p2a_estimate_pricing`, `p2a_run_simulation`, `p2a_discover_preview`, `p2a_render_layout_summary`) bringing total to 15 versioned tools (`x-p2a-schema-version = 1`).
- **Persistent SQLite Approval Bridge:** Persisted pending MCP proposals in SQLite `runtime_runs` (`kind = "mcp_proposal"`, TTL 15m) with cross-restart commit & replay protection, plus Web Canvas approval endpoints (`GET /api/v1/documents/{id}/mcp-proposals` and `POST .../decide`).
- **Real Child-Process `stdio` E2E Tests:** Added `apps/prompt2aws-mcp/tests/stdio_e2e_tests.rs` and `examples/mcp-config.example.json` (Claude Desktop, Cursor, Cline).

### Sprint 2 — Core, CLI, AI Benchmark, IaC Expansion & Public Docs (Track T2)
- **OS Keyring BYOK (`p2a-security`, `p2a-infrastructure`, `prompt2aws-cli`):**
  - Added opt-in `os-keyring` feature (`KeyringSecretStore` via `keyring` crate) while keeping default `p2a-security` 100% `wasm32-unknown-unknown` clean.
  - Layered production secret lookup (`KeyringSecretStore` → `EnvSecretStore`) with graceful fallback in headless CI environments.
  - Added `prompt2aws auth set|status|delete openai|gemini|bedrock` with masked terminal input and contract tests verifying zero secret leakage to stdout/stderr.
- **AI Prompt Engineering & Benchmark Suite (`p2a-ai`):**
  - Added 10-case production AWS prompt benchmark suite (`fixtures/ai-prompts/benchmark-suite.json`) and manual live verification script (`scripts/verify-live-ai.ps1`).
  - Upgraded `prompt.rs` (`p2a-ai-prompt/2`) with a schema-verified 1-shot `TopologyPatch` example and automatic selection-aware context summarization for large diagrams (> 100 nodes).
- **Terraform HCL Template Expansion (`p2a-iac`):**
  - Added rich offline HCL templates for `aws_lb` + `aws_lb_target_group`, `aws_cloudfront_distribution`, `aws_apigatewayv2_api`, `aws_db_instance` (`manage_master_user_password = true`) + `aws_db_subnet_group`, `aws_elasticache_replication_group`, `aws_internet_gateway`, `aws_nat_gateway`, and `aws_iam_role`, achieving 100% mapping across common AWS multi-tier workloads.
- **Public Documentation:**
  - Added `README.md` (with SVG rendered directly by `prompt2aws render`), `CONTRIBUTING.md`, `SECURITY.md`, and `CHANGELOG.md`.

### Sprint 1 — Local Web Canvas & Workbench (Track T1)
- **Server `/api/v1` Expansion (`apps/prompt2aws-server`, `p2a-application`):**
  - Added 10 new endpoints: `from-sample`, `import-yaml`, `topology-patch` (CAS + validator), `documents/generate`, `workbench/terraform`, `workbench/pricing`, `workbench/simulate`, `discovery/preview`, `session/byok` (RAM-only), and bounded SSE `/events` (max 16 concurrent streams).
  - Added CI-safe single-binary `embed-web` feature via `apps/prompt2aws-server/build.rs`.
- **Interactive Web Canvas (`frontend/web`):**
  - Built modular React 19 + `@xyflow/react` + Tailwind CSS v4 workbench strictly rendering Rust `LayoutResult` coordinates/waypoints with zero JS auto-layout and zero browser storage usage (`191.87 kB` gzip total).
  - Added Welcome Empty State, Catalog Sidebar, Properties Panel, AI Assistant Diff Drawer with RAM-only BYOK controls, Terraform/Pricing/Simulation/Discovery Workbench tabs, Version History modal, and 12 Vitest + React Testing Library tests.

### Foundation (Phases 0–9 & Refactor R0–R10)
- Implemented 19-crate Rust Hexagonal modular monolith: `p2a-schema`, `p2a-catalog`, `p2a-validator`, `p2a-layout`, `p2a-export`, `p2a-iac`, `p2a-simulation`, `p2a-ai`, `p2a-ports`, `p2a-security`, `p2a-application`, `p2a-adapters`, `p2a-persistence`, `p2a-infrastructure`, `p2a-wasm`, `prompt2aws-cli`, `prompt2aws-server`, `prompt2aws-mcp`, `prompt2aws-desktop`.
- Added automated 6-gate Hexagonal/Security CI verification (`scripts/check-architecture-gates.ps1`) and GitHub Actions CI (`rust-workspace`, `wasm-pure-core`, `security-gates`, `frontend-web`).
