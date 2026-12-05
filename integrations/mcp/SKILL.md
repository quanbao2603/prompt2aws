---
name: prompt2aws-architect
description: Safe Executable Cloud Architecture workflow for prompt2aws-mcp (read-only inspection, Well-Architected review, drift checks, and approval-gated semantic patches).
---

# `prompt2aws` Agent Skill

Use `prompt2aws-mcp` as an **advisory semantic architect**. Rust owns deterministic layout geometry, AWS scope validation, cryptographic approval tokens, and SQLite CAS persistence.

---

## Mandatory Safe Workflow

Follow these four phases in order whenever analyzing or modifying an AWS architecture document:

### 1. Inspect Semantic Topology (Read-Only)
1. Call `p2a_list_documents` to discover stored `document_id` values.
2. Call `p2a_get_topology` with `{ "document_id": "<id>", "page_id": "<optional>" }`.
   - Returns `document_revision`, `topology_fingerprint`, and semantic `topology`.
   - `layout_overrides` (pinned coordinates/waypoints) and raw Draw.io XML are intentionally stripped.
3. Call `p2a_search_catalog` before introducing new AWS nodes so every `catalog_ref.slug` matches the official catalog.

### 2. Review Architecture & Guardrails (Read-Only)
1. Call `p2a_validate_architecture` (`{ "document_id": "<id>", "strict_aws": true }`) to run 4-layer schema, catalog, AWS scope, and best-practice checks.
2. Call `p2a_review_architecture` (`{ "document_id": "<id>", "monthly_budget_usd": <optional>, "include_not_applicable": false }`) to run the 6-pillar AWS Well-Architected & offline pricing bundle.
3. Call `p2a_evaluate_guardrails` (`{ "document_id": "<id>", "monthly_budget_usd": <optional>, "strict": true }`) to verify whether security/cost guardrails pass or block.
4. Optional read-only analysis tools:
   - `p2a_estimate_pricing` — itemized offline monthly USD cost estimate.
   - `p2a_run_simulation` — bounded discrete-event latency/bottleneck simulation.
   - `p2a_render_layout_summary` — deterministic layout bounds and quality metrics.
   - `p2a_list_versions` — immutable version snapshot history.

### 3. Check Drift Against IaC (Read-Only / Approval-Gated)
1. Call `p2a_validate_iac` (`{ "document_id": "<id>" }` or `{ "hcl_content": "..." }`) for offline static HCL security validation (never executes `terraform apply`).
2. Call `p2a_get_drift_report` (`{ "document_id": "<id>", "source_kind": "terraform|tfjson|cloudformation", "content": "..." }`) for read-only drift inspection.
3. Call `p2a_compare_sources` (`{ "document_id": "<id>", "source_kind": "terraform|tfjson|cloudformation", "content": "...", "policy": "manual_approval_merge" }`) to compute `DriftReport` + directional proposals (`requires_approval: true`).
   - Treat `stale_candidates` as human-reviewed warnings; never auto-delete elements missing from a partial scan.

### 4. Propose Semantic Changes Only (Human Approval Gate)
1. Call `p2a_propose_topology_patch` with `{ "document_id": "<id>", "patch_json": "<TopologyPatch JSON>" }`.
   - Passes through the wire firewall and Edit Gate.
   - Persists a `pending_approval` proposal in SQLite (`runtime_runs`) and returns a diff summary.
   - **Never returns an approval secret and never auto-commits.**
2. Other approval-gated proposal/preview tools (`requires_approval: true`):
   - `p2a_propose_diagram_to_iac` / `p2a_propose_iac_to_diagram`
   - `p2a_import_iac_preview` / `p2a_import_cloudformation_preview`
   - `p2a_generate_terraform` (offline baseline preview only)
   - `p2a_discover_preview` (read-only cloud/MiniStack/mock discovery preview)
   - `p2a_request_restore_version` (persists restore request for human approval)
   - `p2a_export_architecture` (`svg | png | drawio | mermaid` via workspace-relative `out_relative_path` only)
3. Stop and ask the user to review & approve the `proposal_id` in Local Web Canvas or CLI. Only call `p2a_commit_proposal` (`{ "document_id": "<id>", "proposal_id": "<pid>", "expected_document_revision": <rev>, "approval_token_id": "<optional>" }`) **after** explicit human approval.

---

## Non-Negotiable Safety Rules

- **Respect the Human Approval Gate:** Never attempt to self-approve, forge approval tokens, or bypass `pending_approval` proposals.
- **Never emit layout coordinates or raw XML:** Do not put `(x, y)` coordinates, `w`/`h` dimensions, edge waypoints, or `<mxfile>` XML in `p2a_propose_topology_patch`. The wire firewall rejects coordinate tampering, and Rust layout preserves user pins in `layout_overrides`.
- **Never embed secrets:** Never place AWS access keys (`AKIA...`), secret keys, bearer tokens, passwords, or private keys in node metadata, descriptions, or `patch_json`.
- **Never execute cloud/Terraform side effects:** `prompt2aws-mcp` never runs `terraform apply`, `terraform destroy`, or mutating AWS SDK calls.
- **Stay inside `--workspace`:** For `p2a_export_architecture`, always pass a workspace-relative `out_relative_path` without `..` segments.
