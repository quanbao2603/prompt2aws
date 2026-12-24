# Changelog

All notable changes to `prompt2aws` are documented in this file.

## [0.2.0] — Self-Update, Safe Restart & Rollback

- **Official Self-Update & Rollback (`ReleaseUpdatePort`):**
  - Added pure Hexagonal `ReleaseUpdatePort` (`p2a-ports`) and `ReleaseUpdateService` (`p2a-application`) locked to official repository `quanbao2603/prompt2aws`, protected by `WorkspaceLeasePort` and `AuditTrailService`.
  - Added `GithubReleaseUpdateAdapter` (`p2a-adapters`) with DNS-pinned HTTPS `OutboundNetPolicy::for_github_release_update()` (allowlisted GitHub hosts only), 6-hour metadata cache via `ClockPort`, `P2A_DISABLE_UPDATE_CHECK=1` opt-out, offline-safe startup check, `SHA256SUMS.txt` verification, strict allowlisted `.zip`/`.tar.gz` binary extraction (rejecting path traversal & symlinks), same-volume atomic swap with automatic mid-swap rollback, `*.prev` rollback restoration, and shell-free process re-execution.
  - Added SQLite WAL `PRAGMA wal_checkpoint(TRUNCATE)` before server restart so all diagrams, version history, and OS Keyring keys are preserved with zero data loss.
- **CLI (`40` visible commands):** Added `prompt2aws update` (`--check`, `--yes`, `--version`, `--force`, `--rollback`, `--repo`, `--json`).
- **Local Web Server:** Added `/api/v1/system/update/check`, `/api/v1/system/update/apply`, and `/api/v1/system/update/rollback` with strict official-repository enforcement and graceful restart.
- **Local Web Canvas UI:** Added silent startup release check with dismissible update banner (`×`), `Setting` → `Check for Updates` menu item with badge dot, and `AppUpdateModal` (`Update & Restart`, `Rollback Previous Version`, automatic reload preserving `#doc=<id>`).
- **Architecture & Tests:** Expanded to `11/11` Architecture Gates (`4.0`), `4/4` `deslop-please v0.3.0` checks, `1012` passed Rust tests, Vitest & bundle budget (`BUNDLE_BUDGET_PASSED`).

## [0.1.0] — Initial Public Release

- **Three supported entrypoints:** Local Web Canvas (`prompt2aws-server` + React 19 / React Flow `frontend/web`), CLI (`prompt2aws`, `39` visible commands), and MCP Server (`prompt2aws-mcp`, `48` typed tools across `5` toolsets / `5` prompts / `9` resource templates, `stdio` & Streamable HTTP `/mcp`).
- **Local Web Canvas:** 50 curated AWS templates across 5 categories (`Web & App`, `Serverless`, `Containers`, `Data & AI`, `Enterprise`), deterministic Rust Layout Engine v2 + orthogonal routing, compact `Icon`/`Card` modes, inline multi-page rename & page tabs, `Auto Layout`, `Traffic Playback & Chaos Kill` (live packet flow + dead-edge/downstream cutoff), WebRTC P2P E2EE collaboration (`Collab`), `14`-step interactive `Tour Guide`, dismissible toast notifications, and Command Palette (`Ctrl+K`).
- **6 Analysis & Cloud Workbenches:**
  - `Findings` (`38` Well-Architected rules `aws-wa-guardrails/1.2`, 3-tab Actionable / Verification Checklist / Verified scope, 1-click Auto-Fix + Cost Delta, Waivers, Live AWS Governance).
  - `Drift` (IDE syntax-highlighted editor, Live Cloud Compare, workspace IaC files, 2-way 3-step atomic sync).
  - `Terraform` (HCL / CloudFormation / AWS CDK TS IDE view, static + sandbox validation, AI Enhance diff).
  - `Pricing` (auto-synced official AWS Bulk Price List, Workload Presets, What-If overrides, Live AWS Price List API with 24h SQLite quote cache).
  - `Simulation` (v2 RPS / Burst / Routing / Control-Flow + What-If Fault Injection).
  - `Discovery` (Mock / MiniStack / AWS Live + inline AWS SSO + loopback `MiniStack Sandbox` with 8 Mini-Consoles & Hybrid Simulation).
- **Exports & Imports:** SVG, `1x–4x` PNG (embedded `Roboto-Regular.ttf`), single & multi-page PDF, Draw.io XML (`single` / `multipage`), Mermaid, Architecture Specification (`.md`), canonical `.p2a.yaml`/`.json`, ZIP bundles; Mermaid & direct `.tf`/CFN/Draw.io imports.
- **Persistence & Security:** SQLite WAL `v9` (`0009_aws_pricing_quote_cache.sql`), logical Undo/Redo cursor, volatile RAM session BYOK & AWS SSO credentials, OS Keyring profiles, DNS-pinned SSRF defense, zero browser storage, zero telemetry, approval-gated mutations, and `11/11` Architecture Gates `4.0`.
- **Documentation & Release Automation:** `GUIDE.md` (full User & AI Agent guide), redesigned `README.md`, `integrations/mcp/README.md`, `docs/RELEASE_SECURITY_AND_RECOVERY.md`, and automated GitHub Release workflow (7 native targets, `SHA256SUMS.txt`, CycloneDX SBOM, `release-manifest-v1.0.json`, SLSA build provenance).

## [Unreleased] — Executable Cloud Architecture, Quality & Focused Surface Cleanup

### ADR-019 — Retire Tauri Desktop
- **Three supported entrypoints:** Removed `apps/prompt2aws-desktop`, the Tauri v2 host, frontend Tauri IPC transports/parity checks, and Desktop-specific CI/release installer/SBOM steps. The supported product surfaces are now Local Web Canvas, CLI, and MCP Server; local SQLite/workspace data is preserved and remains accessible through those surfaces.
- **Architecture impact:** Kept the shared Rust core/application/ports and all 13 pure core crates unchanged. Historical ADR-008/ADR-018 and milestone notes remain as history; ADR-019 supersedes their Desktop delivery decisions.

### Wave EXT-D — Focused Entrypoint Architecture & Verified Documentation (historical milestone; superseded by ADR-019 for Desktop scope)
- **Focused Local-First Architecture (`ADR-015`):** At that milestone, focused repository entrypoints, CI/release pipelines, and documentation on **Local Web Canvas (`prompt2aws-server` + `frontend/web`)**, **MCP Server (`prompt2aws-mcp`)**, **CLI (`prompt2aws-cli`)**, and **Desktop (`prompt2aws-desktop` / Tauri v2)**, while preserving all **13 pure Hexagonal core crates** free of OS, network, Tokio, SQLite, and keyring dependencies and keeping all **10/10 Architecture Gates** enforced.
- **Verified Documentation (`README.md`, `CHANGELOG.md`, `integrations/mcp/`):** Re-inventoried live source counts (**38** `p2a_*` MCP tools across 5 toolsets, **10** resource URI shapes, **5** advisory prompts, **25** visible CLI subcommands / **26** `Commands` variants, **23** Well-Architected rules, **13** pure Hexagonal core crates) and documented additive Q2 compatibility, format fidelity limits, and `Unknown`/manual Auto-Fix rules honestly.

### Wave EXT-C — Bounded Serverless IaC & Evidence-Gated Well-Architected Rules
- **Gate 9 Structural Splits (`p2a-iac`, `p2a-well-architected`):** Split `cfn_import`, `hcl_validate`, `hcl_emit`, `tf_import`, `security_emit`, `cfn_emit`, and `rules/security` into cohesive submodules (`<= 389 LOC` max, 100% pure core with zero OS/network/runtime dependencies).
- **Bounded Serverless IaC Subset (`p2a-iac`):** Added Terraform HCL & CloudFormation emit/import support for EventBridge rules/targets (`aws_cloudwatch_event_rule`/`target`, `AWS::Events::Rule`), Lambda metric alarms (`aws_cloudwatch_metric_alarm`, `AWS::CloudWatch::Alarm`, never fabricating thresholds), CloudWatch log groups (`aws_cloudwatch_log_group`, `AWS::Logs::LogGroup`, never shortening retention), SSM `String`/`StringList` & Terraform `SecureString` (`sensitive = true` variable ref + `IAC_TF_SSM_SECURESTRING_STATE_RISK`), and `aws_lambda_permission` / `AWS::Lambda::Permission` separate from Bedrock execution-role IAM (`IAC_IAM_EVIDENCE_INCOMPLETE`).
- **Explicit CloudFormation `SecureString` Guard:** CloudFormation `AWS::SSM::Parameter` creation of `SecureString` is explicitly unsupported and emits `IAC_CFN_SECURESTRING_UNSUPPORTED` rather than downgrading to `String` or generating custom Lambda workarounds.
- **Evidence-Gated Well-Architected Rules (`p2a-well-architected`, 23 Rules):** Added `REL-LAMBDA-FAILURE-001`, `REL-EVENTBRIDGE-DELIVERY-001`, `OPS-LOG-RETENTION-001`, `SEC-SSM-SECURESTRING-KMS-001` (recognizes default `alias/aws/ssm` KMS encryption), manual-only `SEC-SSM-RUNTIME-DECRYPT-001` (`Unknown` when SDK call evidence is absent; never modifies IAM for `WithDecryption=true`), and evidence-gated `SEC-IAM-WILDCARD-001` narrowing with explicit `Pass | Fail | Unknown | NotApplicable` statuses and deterministic `ruleset_hash`.

### Waves DQA-1..5 — Edge Semantics, Layout Engine v2, Canvas Parity & Serverless Oracle
- **DQA-1 (`Edge.description`, Export Fidelity & `p2a-ai-prompt/6`):**
  - Added backward-compatible optional `Edge.description` and tri-state `EdgeChanges.description` (omitted / set / `null`-clear) while keeping `schema_version = 1`, `spec_revision = "1.2"`, `patch_version = 1`, and SQLite migration `v6` unchanged; preserves `layout_overrides` and baseline digests when omitted/`None`; enforces `16 KiB`/edge, `256 KiB`/AI page, and `1 MiB`/document limits.
  - Advertised additive `edge_description` capability on `GET /api/v1/health` and MCP `initialize` (`capabilities.experimental`).
  - Upgraded SVG (`<title>`/`<desc>` XML escaping), Draw.io (`<object p2a_description>` export & `xml_parser` round-trip), and Mermaid/PNG (`Lossy` fidelity + `EXPORT_FIDELITY_EDGE_DESCRIPTION_OMITTED` warnings).
  - Bumped `SYSTEM_PROMPT_VERSION` to `p2a-ai-prompt/6` with §1.3 label targets, rich `Edge.description` placement, and ADR-014 Serverless No-VPC Region boundary guidance.
- **DQA-2 (Validator Quality Diagnostics & Conservative AI Hygiene):**
  - Added pure non-mutating `Severity::Warning` diagnostics (`VALIDATOR_BP_EMPTY_CONTAINER`, `VALIDATOR_BP_ORPHAN_AWS_NODE`, `VALIDATOR_BP_VERBOSE_EDGE_LABEL`, `VALIDATOR_BP_DUPLICATE_ACTOR_LABEL`, `VALIDATOR_AMBIGUOUS_BOUNDARY`, `VALIDATOR_NON_STRING_DESCRIPTION_METADATA`) without triggering extra LLM self-healing rounds.
  - Added conservative `p2a-hygiene/1` normalizer (`topology_hygiene/`) across all AI generation/edit/vision modes (excluding manual/import paths) and surfaced bounded, redacted `NormalizationReport` on `AiProposalPreview` and `McpProposalPreviewBundle` before human approval.
- **DQA-3 (Pure Rust `LAYOUT_ENGINE_VERSION = 2`):**
  - Implemented pure-Rust UAX #29 grapheme-safe `wrap_edge_label_bounded` (`160px` max content width, max 2 lines, grid-snapped outer `label_rect`, `EdgeRoute.label_lines` / `label_truncated`), 4-direction + LCA smart port candidates with shared A* budget and manual pin precedence, adaptive spacing with checked `i64` arithmetic, bounded lexicographic label scorer (`<= 1,000,000` checks/page), 10 `#[serde(default)]` real collision/coverage counters on `LayoutQualityMetrics`, and zero-regression golden ratchets.
- **DQA-4 (Canvas, Inspector, Clipboard & SVG/PNG Parity):**
  - Aligned `OrthogonalRustEdge.tsx`, `AwsServiceNode.tsx`, and `AwsContainerNode.tsx` with Rust `label_rect` / `label_lines` / `header_rect`; added keyboard/touch accessible `Edge.description` editing in `EdgePropertiesForm.tsx` / `PropertiesPanel.tsx` (omitted/set/`null`-clear without duplicate revisions) and read-only string `metadata.description`; preserved `description`, `iac_dependency`, and `simulation_action` across `clipboardAlign.ts` / `clipboardSnapshot.ts`.
- **DQA-5 (Synthetic `Serverless Incident Remediation` Oracle & Stress Suites):**
  - Added sanitized synthetic `Serverless Incident Remediation` fixtures (`fixtures/long_spec/serverless_incident_remediation.md`, `fixtures/schema/serverless_incident_remediation.p2a.yaml`) with multi-layer semantic, hygiene, geometry (8 direction/mode configs with 0 hard/collinear/label collisions), long-spec stress, and Playwright regression suites (`477` Rust tests + `136` Vitest + `16` Playwright at DQA-5).

### Wave EXT-A — Frontend Bundle Budget Headroom
- Reduced `frontend/web` initial load from `214.94 KiB` to `194.04 KiB` gzip (`<= 198 KiB` target) and total bundle from `274.11 KiB` to `259.94 KiB` gzip (`<= 260 KiB` target, `app-core` `23.15 KiB` <= `25 KiB`) via lazy AI/mutation/view decoupling and CSS/icon pruning while preserving exact `VENDOR_CHUNK_PREFIXES` and hard budget caps (`215` / `275` / `25 KiB`). After `DQA-4` UI parity additions, bundle remained safely within hard gates (`195.22 KiB` initial, `261.71 KiB` total, `24.03 KiB` app-core).

### Wave EXT-B — Gate 9 Structural Refactor
- Split 9 production files `>540 LOC` (`parser.rs`, `net_policy.rs`, `planner.rs`, `loop_engine.rs`, `render.rs`, `app_services.rs`, `proposals.rs`, `bedrock.rs`, `runs.rs`) into `<400 LOC` modular submodules with zero behavior or public API changes and dedicated characterization tests.

### Waves WLP, MCP-0..7, CLI-0..7 & R11–R17
- **SQLite Migration `v6` & Unified Proposals (`WLP`, `ADR-013`):** Added `0006_unified_proposals_and_delete_receipts.sql` unifying 5 proposal kinds (`mcp_proposal`, `long_spec_preview`, `mcp_restore_request`, `mcp_delete_request`, `drift_sync_proposal`) with CAS `state_revision`, durable terminal delete receipts, WAL inbox notifications, and Web Canvas Approval Inbox.
- **MCP Server Upgrade (`MCP-0..7`):** Expanded `prompt2aws-mcp` to **38 versioned tools** across 5 toolsets (`core`, `lifecycle`, `ai`, `workbench`, `eca`), MCP `2025-03-26`, `x-p2a-result-version: 2`, bounded async stdio worker pool (`--max-active`, `--deadline-secs`, `--read-only`, `--toolsets`), **10 zero-mutation resource URI shapes**, **5 advisory prompts**, cursor pagination, and cross-process DB v6 parity tests.
- **CLI Upgrade (`CLI-0..7`):** Expanded `prompt2aws` CLI to **25 visible subcommands** (26 `Commands` variants), global `--workspace`/`--db`/`--catalog`/`-q`, `docs` (`workspace`), `proposals`, `init`, `ask`, `models`, `doctor`, SARIF 2.1.0 + `--autofix` on `review`, multi-page/zip `render`, `sync diff/propose/apply`, and typed exit codes (`0, 1, 2, 3, 4, 130`).
- **Hexagonal Pure-Core Hardening (`R11–R17`):** Extracted `p2a-security-core`, `p2a-well-architected`, and `p2a-drift` as pure OS/network-free core crates; hardened `scripts/check-architecture-gates.ps1` to 10/10 automated Hexagonal/security/bundle gates across the pure core crates and a single `AppContainer` composition root.

### Post-5-Sprint Production Hardening (Sprints 0–6)
- **Verification Evidence & Bundle Budget:** Added reproducible 10-gate evidence runner (`scripts/run-verification-evidence.ps1` → `artifacts/verification/<date>/manifest.json`), code-split Vite chunks (`index.js` 17.32 KiB gzip, lazy `WorkbenchViews` 4.07 KiB gzip) with automated CI budget gate (`frontend/web/scripts/check-bundle-budget.mjs`), accessibility (`:focus-visible`, `prefers-reduced-motion`, offline/retry banners), and real Playwright Chrome E2E (`frontend/web/e2e/canvas.spec.ts`) wired into `.github/workflows/ci.yml`.
- **Persistence, Concurrency & Security Hardening:** Added SQLite backup/corruption recovery & future-migration rejection tests, Windows `mklink /J` junction/symlink escape tests, concurrent two-writer (Web + MCP) CAS conflict tests, SSE disconnect/error-envelope tests, and 8-field `ApprovalTokenGuard` binding tests.
- **MCP, AWS Operational Safety & Dependency Risk Register:** Added MCP protocol replay fixture (`fixtures/mcp/protocol-replay.jsonl`), AWS endpoint SSRF/redirect blocking + re-discovery pin preservation tests, least-privilege IAM policy (`examples/aws-readonly-policy.json`), manual AWS ReadOnly sandbox harness (`scripts/verify-aws-sandbox-readonly.ps1` — status: `automated-wire-verified-manual-sandbox-pending`), Dependency Risk Register (`docs/DEPENDENCY_RISK_REGISTER.md`), Release Security & Recovery Guide (`docs/RELEASE_SECURITY_AND_RECOVERY.md`), upgraded direct workspace `base64` to `0.23`, and added post-build binary/Tauri/SBOM/checksum verification + dynamic signing (`unsigned-preview` vs `signed-production`) in `.github/workflows/release.yml`.
- **Compatibility, Fuzzing & Scale Budget:** Added schema `1.1 → 1.2` + future-version rejection tests, YAML/JSON & Draw.io XML/XXE fuzz resilience tests, and 120-node determinism + 1,000-node ceiling budget tests in `p2a-layout`.

### Sprint 5 — Layout 2F.2/2F.3, Tauri v2 Desktop & Release Pipeline (Track T5)
- **Layout `2F.2` & `2F.3` (`p2a-layout`):** Implemented minimum-edge-span rank tightening (`rank.rs`) and 4-bias Brandes–Köpf cross-axis balancing (`place.rs`) in pure integer math; reduced Golden #1 crossings `18 → 12` (-33.3%) and bends `66 → 60`, Golden #2 crossings `2 → 0` (-100%), bends `10 → 6`, and edge length `888 → 736` while keeping `0/7` hard violations and byte determinism.
- **Tauri v2 Desktop Shell & Release Pipeline:** Added `apps/prompt2aws-desktop/src-tauri/` (`#[tauri::command]` wrappers over `DesktopIpcBridge`), `capabilities/default.json`, `icons/icon.svg`, automatic `window.__TAURI_INTERNALS__` detection in `frontend/web/src/api/client.ts`, and `.github/workflows/release.yml` (Windows/Linux/macOS binaries + Tauri installers + `SHA256SUMS.txt` + CycloneDX SBOM + `release-manifest-v1.0.json`).

### Sprint 4 — AWS Live Discovery, CloudWatch Logs, Online Pricing & MiniStack (Track T4)
- **Opt-In `aws-live` Adapters (`p2a-adapters`, `p2a-ports`, `p2a-infrastructure`, `prompt2aws-cli`):**
  - Added pure-Rust AWS SigV4 signing (`sigv4.rs`) and `AwsLiveDiscoveryAdapter`, `AwsLiveLogsAdapter`, and `AwsOnlinePricingAdapter` (`CloudPricingPort`) behind feature flag `aws-live` (`default = []`, zero default runtime overhead).
  - Supports multi-page pagination with `MAX_DISCOVERED_RESOURCES` truncation, RouteTable Public/Private Subnet classification, ELBv2 TargetHealth & Lambda EventSourceMapping edge inference, per-service `AccessDenied` partial failure isolation, bounded `ThrottlingException` retry backoff, and mandatory log secret redaction.
  - Added `prompt2aws discover --target aws --profile <name>`, `docker/docker-compose.ministack.yml`, `scripts/verify-ministack-live.ps1`, and full loopback HTTP wire tests (`aws_live_wire_tests.rs`).

### Sprint 3 — MCP Server 15 Tools, SQLite Approval Bridge & `stdio` E2E (Track T3)
- **Expanded MCP Tool Catalog (`prompt2aws-mcp`):** Added 6 Workbench & Creation tools (`p2a_create_document`, `p2a_generate_terraform`, `p2a_estimate_pricing`, `p2a_run_simulation`, `p2a_discover_preview`, `p2a_render_layout_summary`) bringing total to 15 versioned tools (`x-p2a-schema-version = 1`).
- **Persistent SQLite Approval Bridge:** Persisted pending MCP proposals in SQLite `runtime_runs` (`kind = "mcp_proposal"`, TTL 15m) with cross-restart commit & replay protection, plus Web Canvas approval endpoints (`GET /api/v1/documents/{id}/mcp-proposals` and `POST .../decide`).
- **Real Child-Process `stdio` E2E Tests:** Added `apps/prompt2aws-mcp/tests/stdio_e2e_tests.rs` and `examples/mcp-config.example.json` (Claude Desktop, Cursor, Cline).

### Sprint 2 — Core, CLI, AI Benchmark, IaC Expansion & Public Docs (Track T2)
- **OS Keyring BYOK (`p2a-security`, `p2a-infrastructure`, `prompt2aws-cli`):**
  - Added opt-in `os-keyring` feature (`KeyringSecretStore` via `keyring` crate) while keeping default `p2a-security` free of native OS keyring linkage.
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
- Implemented the Rust Hexagonal modular monolith (`p2a-schema`, `p2a-catalog`, `p2a-validator`, `p2a-layout`, `p2a-export`, `p2a-iac`, `p2a-simulation`, `p2a-ai`, `p2a-ports`, `p2a-security`, `p2a-application`, `p2a-adapters`, `p2a-persistence`, `p2a-infrastructure`, `prompt2aws-cli`, `prompt2aws-server`, `prompt2aws-mcp`, `prompt2aws-desktop`).
- Added automated 6-gate Hexagonal/Security CI verification (`scripts/check-architecture-gates.ps1`) and GitHub Actions CI (`rust-workspace`, `security-gates`, `frontend-web`).
