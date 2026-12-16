import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";

import type { GovernanceApiPort } from "../../api/client";
import type { ArchitectureFinding, ArchitectureReviewBundle, DriftCompareResponse, FindingAutoFixPreview } from "../../api/types";
import { DriftWorkbenchView } from "./DriftView";
import { FindingsWorkbenchView } from "./FindingsView";

const U10_RULE_IDS = [
  "SEC-BEDROCK-GUARDRAILS-001",
  "OPS-BEDROCK-LOGGING-001",
  "COST-BEDROCK-TOKEN-BUDGET-001",
  "SEC-APIGW-AUTH-001",
  "REL-APIGW-THROTTLING-001",
  "SEC-CLOUDFRONT-OAC-001",
  "SEC-CLOUDFRONT-WAF-001",
  "REL-ECS-MULTIAZ-001",
  "REL-EKS-MULTIAZ-001"
] as const;

const AUTOFIX_RULES = new Set([
  "SEC-BEDROCK-GUARDRAILS-001",
  "OPS-BEDROCK-LOGGING-001",
  "REL-APIGW-THROTTLING-001",
  "SEC-CLOUDFRONT-OAC-001"
]);

function makeFinding(ruleId: string, idx: number): ArchitectureFinding {
  return {
    finding_id: `f_${idx}`,
    rule_id: ruleId,
    pillar: ruleId.startsWith("REL-")
      ? "reliability"
      : ruleId.startsWith("COST-")
        ? "cost_optimization"
        : ruleId.startsWith("OPS-")
          ? "operational_excellence"
          : "security",
    severity: ruleId.startsWith("SEC-") ? "high" : "medium",
    status: "open",
    affected_ids: [`node_${idx}`],
    title: `Rule ${ruleId}`,
    rationale: `Detected gap for ${ruleId}`,
    evidence: [],
    remediation: [{ step: `Remediate ${ruleId}`, iac_hint: "add canonical metadata" }],
    confidence: "high",
    source_fingerprint: "sha256:fp",
    rule_version: "1.1",
    autofix_available: AUTOFIX_RULES.has(ruleId)
  };
}

function makeApiStub(): GovernanceApiPort {
  const bundle: ArchitectureReviewBundle = {
    review: {
      engine_version: "1.0",
      ruleset_version: "aws-wa-guardrails/1.1",
      ruleset_hash: "sha256:rules",
      document_id: "doc_u10",
      document_revision: 3,
      topology_fingerprint: "sha256:topo",
      strict_guardrails: false,
      guardrail_passed: false,
      summary: {
        total_findings: U10_RULE_IDS.length,
        open_count: U10_RULE_IDS.length,
        unknown_count: 0,
        waived_count: 0,
        expired_waivers_count: 0,
        not_applicable_count: 0,
        blocking_guardrails: 2,
        by_severity: { high: 5, medium: 4 },
        by_pillar: { security: 4, reliability: 3, cost_optimization: 1, operational_excellence: 1 }
      },
      findings: U10_RULE_IDS.map((r, i) => makeFinding(r, i))
    },
    pricing: {
      engine_version: "1.0",
      price_source: "catalog-baseline",
      effective_date: "2026-12-01",
      ttl_days: 30,
      confidence: "medium",
      currency: "USD",
      region: "us-east-1",
      document_id: "doc_u10",
      document_revision: 3,
      topology_fingerprint: "sha256:topo",
      line_items: [],
      totals_by_container: {},
      total_monthly_usd_min: 100,
      total_monthly_usd_est: 120,
      total_monthly_usd_max: 140,
      unpriced_node_ids: []
    },
    markdown_report: "# Review"
  };

  const driftResp: DriftCompareResponse = {
    document_id: "doc_u10",
    document_revision: 3,
    requires_approval: true,
    base_topology_fingerprint: "sha256:topo",
    comparison: {
      import_preview: {
        source_kind: "terraform_source",
        source_id: "main.tf",
        mapped_count: 4,
        unknown_resources: [],
        requires_approval: true,
        warnings: []
      },
      drift: {
        report_id: "drift_1",
        policy: "manual_approval_merge",
        diagram_id: "doc_u10",
        diagram_revision: 3,
        diagram_topology_fingerprint: "sha256:topo",
        source_kind: "terraform_source",
        source_id: "main.tf",
        source_fingerprint: "sha256:src",
        items: [
          {
            identity_key: "tf:aws_bedrock_inference_profile.ai",
            element_id: "bedrock_ai",
            resource_type: "amazon-bedrock",
            kind: "conflict",
            severity: "high",
            stale_candidate: false,
            field_diffs: [
              { field: "guardrail_id", diagram_value: null, source_value: "\"prod-guardrail\"" },
              { field: "guardrails_enabled", diagram_value: "false", source_value: "true" },
              { field: "invocation_logging_enabled", diagram_value: null, source_value: "true" }
            ],
            recommended_action: "Approve Bedrock guardrail & logging sync",
            requires_approval: true
          },
          {
            identity_key: "tf:aws_cloudfront_distribution.cdn",
            element_id: "cdn_web",
            resource_type: "amazon-cloudfront",
            kind: "conflict",
            severity: "high",
            stale_candidate: false,
            field_diffs: [
              { field: "origin_access_control", diagram_value: null, source_value: "\"oac-main\"" },
              { field: "oac_enabled", diagram_value: "false", source_value: "true" },
              { field: "waf_web_acl_id", diagram_value: null, source_value: "\"acl-prod\"" }
            ],
            recommended_action: "Approve OAC & WAF sync",
            requires_approval: true
          },
          {
            identity_key: "tf:aws_apigatewayv2_api.api",
            element_id: "api_main",
            resource_type: "amazon-api-gateway",
            kind: "conflict",
            severity: "high",
            stale_candidate: false,
            field_diffs: [
              { field: "authorizer_type", diagram_value: null, source_value: "\"COGNITO\"" },
              { field: "throttling_rate_limit", diagram_value: null, source_value: "50" },
              { field: "throttling_burst_limit", diagram_value: null, source_value: "100" }
            ],
            recommended_action: "Approve API Gateway auth & throttle sync",
            requires_approval: true
          },
          {
            identity_key: "tf:aws_eks_cluster.eks",
            element_id: "eks_app",
            resource_type: "amazon-elastic-kubernetes-service",
            kind: "conflict",
            severity: "high",
            stale_candidate: true,
            field_diffs: [{ field: "az_count", diagram_value: "1", source_value: "2" }],
            recommended_action: "Approve multi-AZ sync",
            requires_approval: true
          }
        ],
        stale_candidates: ["eks_app"],
        in_sync_count: 1,
        requires_approval: true
      },
      source_to_diagram_proposal: {
        proposal_id: "prop_s2d",
        document_id: "doc_u10",
        document_revision: 3,
        requires_approval: true,
        layout_pins_preserved: true,
        stale_candidates_preserved: ["eks_app"],
        topology_patch: { summary: "Sync diffs", operations: [] }
      },
      diagram_to_iac_proposal: {
        proposal_id: "prop_d2i",
        document_id: "doc_u10",
        document_revision: 3,
        requires_approval: true,
        presentation_only_skipped: false,
        operations: [],
        proposed_hcl_preview: ""
      }
    }
  };

  return {
    getReview: vi.fn().mockResolvedValue({ document_id: "doc_u10", document_revision: 3, bundle }),
    previewFindingAutofix: vi.fn().mockResolvedValue({
      auto_fix: {
        finding_id: "f_0",
        rule_id: "SEC-BEDROCK-GUARDRAILS-001",
        patch: { target_page_id: "page_main", base_topology_fingerprint: "sha256:topo", summary: "Enable Bedrock Guardrails", operations: [] },
        summary: "Enable Bedrock Guardrails",
        rationale: "Attach guardrail_id",
        requires_approval: true
      },
      guardrail_preview: {
        committed: false,
        proposed_review: bundle.review,
        cost_delta: {
          before_estimate: bundle.pricing,
          proposed_estimate: bundle.pricing,
          delta_monthly_usd: 0,
          percentage_delta: 0,
          assumptions_changed: []
        },
        iac_proposal: null
      },
      edit_gate_fingerprint: "sha256:topo",
      committed: false
    } as unknown as FindingAutoFixPreview),
    validateIac: vi.fn().mockResolvedValue({
      document_id: "doc_u10",
      files_validated: 1,
      report: { valid: true, mode: "offline-static", files_hashes: {}, block_count: 1, resource_addresses: ["aws_s3_bucket.web"], diagnostics: [] }
    }),
    compareDrift: vi.fn().mockResolvedValue(driftResp),
    listWorkspaceIacFiles: vi.fn().mockResolvedValue([]),
    compareDriftPath: vi.fn().mockResolvedValue(driftResp),
    applyDriftSync: vi.fn().mockResolvedValue({ applied: true }),
    previewDriftToDiagram: vi.fn(),
    listWorkspaceWaivers: vi.fn().mockResolvedValue({
      configured: false,
      default_waivers_file: null,
      file_exists: false,
      waivers: []
    }),
    createWorkspaceWaiver: vi.fn(),
    updateWorkspaceWaiver: vi.fn(),
    deleteWorkspaceWaiver: vi.fn(),
    importIacPreview: vi.fn().mockResolvedValue({
      api_version: "v1",
      requires_approval: true,
      preview: { source_kind: "terraform_source", document: {} as never }
    })
  };
}

describe("U10 Governance views", () => {
  it("renders all 9 U10 rule IDs and triggers Preview Fix for autofixable findings", async () => {
    const api = makeApiStub();
    const onPreview = vi.fn();
    render(
      <FindingsWorkbenchView
        api={api}
        docId="doc_u10"
        onHighlightAffected={vi.fn()}
        onJumpToCanvas={vi.fn()}
        onPreviewAutofix={onPreview}
      />
    );

    for (const ruleId of U10_RULE_IDS) {
      await waitFor(() => {
        expect(screen.getByText(ruleId)).toBeTruthy();
      });
    }

    const fixButtons = screen.getAllByRole("button", { name: /Preview Fix/i });
    expect(fixButtons).toHaveLength(4);
    const fixBtn = screen.getByTestId("preview-fix-f_0");
    fireEvent.click(fixBtn);
    await waitFor(() => {
      expect(onPreview).toHaveBeenCalledTimes(1);
    });
  });

  it("renders U10 property field_diffs and severity in DriftWorkbenchView", async () => {
    const api = makeApiStub();
    render(<DriftWorkbenchView api={api} docId="doc_u10" topologyFingerprint="sha256:topo" />);

    const cmpBtn = await screen.findByRole("button", { name: /Compare Sources/i });
    fireEvent.click(cmpBtn);

    for (const field of [
      "guardrail_id:",
      "guardrails_enabled:",
      "invocation_logging_enabled:",
      "origin_access_control:",
      "oac_enabled:",
      "waf_web_acl_id:",
      "authorizer_type:",
      "throttling_rate_limit:",
      "throttling_burst_limit:",
      "az_count:"
    ]) {
      await waitFor(() => {
        expect(screen.getByText(field)).toBeTruthy();
      });
    }
    expect(screen.getByText(/stale_candidate/i)).toBeTruthy();
  });
});
