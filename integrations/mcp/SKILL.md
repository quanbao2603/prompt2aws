---
name: prompt2aws-architect
description: Safe Executable Cloud Architecture workflow for prompt2aws-mcp (38 tools across 5 toolsets, 10 zero-mutation resources, 5 prompts, Edge.description capability negotiation, Well-Architected review, AI ask/edit, drift triage, and approval-gated proposals).
---

# `prompt2aws` Agent Skill

Use `prompt2aws-mcp` as an **advisory semantic architect**. Rust owns deterministic layout geometry (`LAYOUT_ENGINE_VERSION = 2`), AWS scope validation, cryptographic approval tokens, and SQLite CAS persistence (`v6`).

---

## Mandatory Safe Workflow

### 0. Negotiate Capabilities (`initialize`)
- Verify `capabilities.experimental.edge_description === true` and `max_edge_description_bytes` (`16384`) on `initialize` before sending `Edge.description` mutations.
- Keep `schema_version = 1`, `spec_revision = "1.2"`, and `patch_version = 1` assumptions intact; never emit `description` mutations to peers lacking capability advertisement.

### 1. Inspect Semantic Topology & Workspace (Read-Only)
1. Call `p2a_list_documents` (supports `cursor`) and `p2a_list_pages` to discover documents and pages.
2. Call `p2a_get_topology` (`{ "document_id": "<id>", "page_id": "<optional>", "section": "summary|containers|nodes|edges", "cursor": "<optional>" }`).
   - Returns `document_revision`, `topology_fingerprint`, `page_metadata`, and paginated semantic topology including redacted, bounded `Edge.description` strings.
   - `layout_overrides` and raw Draw.io XML are strictly stripped. For large topologies (up to 2,000 nodes / 5,000 edges), paginate using `section` and `nextCursor` to stay well inside the `256 KiB` preview target / `512 KiB` frame ceiling.
3. Call `p2a_search_catalog` before adding AWS services, and `p2a_list_model_profiles` to check sanitized AI model readiness.
4. Prefer zero-mutation MCP resources (`p2a://catalog/summary`, `p2a://samples`, `p2a://models`, `p2a://documents/{id}/{topology,validation,pages,review,pricing,versions}`, `p2a://proposals/{id}`) when read-only snapshots suffice.

### 2. Review Architecture, Cost & AI Q&A (Read-Only)
1. `p2a_validate_architecture` (`strict_aws`) — 4-layer schema, catalog, AWS scope, and best-practice checks (including non-blocking `VALIDATOR_BP_*` quality warnings).
2. `p2a_review_architecture` & `p2a_evaluate_guardrails` — 6-pillar AWS Well-Architected (23 rules) & strict security/cost guardrails. Respect `Unknown` findings when metadata is missing (e.g. `SEC-SSM-RUNTIME-DECRYPT-001` requires SDK call evidence and manual code remediation; never fabricate IAM fixes for `WithDecryption=true`).
3. `p2a_ask_architecture` — read-only Q&A against the redacted coordinate-free diagram (zero mutations).
4. `p2a_estimate_pricing` (supports `page_id` & bounded `what_if_overrides`), `p2a_run_simulation`, `p2a_render_layout_summary`, `p2a_list_versions`, `p2a_diff_version`, `p2a_list_proposals`, `p2a_get_proposal` (paginates large candidates & redacted `Edge.description` without calling AI), `p2a_list_audit_events`.

### 3. Check & Triage Drift Against IaC
1. `p2a_list_workspace_iac_files` — lists bounded workspace-relative Terraform/CFN/CDK files.
2. `p2a_validate_iac` — offline static HCL security check (never runs `terraform apply`).
3. `p2a_get_drift_report` — read-only drift inspection.
4. `p2a_compare_workspace_drift` / `p2a_compare_sources` / `p2a_propose_diagram_to_iac` / `p2a_propose_iac_to_diagram` — persist durable approval-gated proposals (`requires_approval: true`); preserve `stale_candidates` for human review. Note that CloudFormation `AWS::SSM::Parameter` creation of `SecureString` is unsupported (`IAC_CFN_SECURESTRING_UNSUPPORTED`).

### 4. Propose Changes & Wait for Human Approval
All proposal-creating tools persist `pending_approval` records in SQLite (`runtime_runs`) and **never** auto-commit or return approval secrets:
- Core/AI: `p2a_propose_topology_patch` (supports `add_edge` / `update_edge` with omitted / set / `null`-clear `description` while preserving `layout_overrides`), `p2a_generate_architecture_preview`, `p2a_propose_ai_edit`.
  - AI generation/edit proposals run conservative hygiene (`p2a-hygiene/1`) and store a redacted `NormalizationReport` on `McpProposalPreviewBundle` (`normalization_report`) for human inspection before approval; `p2a_get_proposal` inspects the exact normalized candidate (`proposed_doc` / `preview.proposed_document`).
- Import/Discovery/Auto-Fix: `p2a_import_iac_preview`, `p2a_import_cloudformation_preview`, `p2a_discover_preview`, `p2a_preview_finding_autofix`.
- Lifecycle/Export: `p2a_create_document`, `p2a_duplicate_document`, `p2a_request_restore_version`, `p2a_request_delete_document`, `p2a_generate_terraform` (`terraform|cloudformation|cdk`), `p2a_export_architecture` (`svg|png|drawio|mermaid|yaml|json|drawio_multipage`, `theme`, PNG `scale 1..=4`; note `mermaid` and `png` are `Lossy` for `Edge.description` and emit `EXPORT_FIDELITY_EDGE_DESCRIPTION_OMITTED` warnings).

Ask the human user to approve the `proposal_id` in Local Web Canvas (which surfaces `NormalizationReport` alongside visual diffs) or CLI (`prompt2aws proposals approve <id>`). Only call `p2a_commit_proposal` after explicit human approval.

---

## Non-Negotiable Safety Rules

- **Respect the Human Approval Gate & Error Contract v2:** Never attempt self-approval or forge tokens. Expect `isError: true` with `structuredContent.error.code` for business/policy/conflict failures.
- **Prompts do NOT grant approval:** MCP prompts (`design_from_prd`, `well_architected_audit`, `guardrail_remediation`, `iac_drift_triage`, `cost_review`) are advisory workflows only.
- **Keep labels concise & details in `Edge.description`:** Target concise labels (`<= 42` chars on edges) and place protocol/API/security details in `Edge.description` (`<= 16 KiB`/edge); never coerce non-string `metadata.description`.
- **Never emit layout coordinates, XML, or secrets:** No `(x, y)`, waypoints, `<mxCell>`, `AKIA...`, API keys, or `../` paths.
