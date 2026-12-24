import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import type { GovernanceApiPort } from "../../api/client";
import type { ArchitectureFinding, ArchitectureReviewBundle, DriftCompareResponse, FindingAutoFixPreview, LiveGovernanceReviewBundle } from "../../api/types";
import { AwsLiveGovernancePanel } from "./AwsLiveGovernancePanel";
import { FindingCard } from "./FindingCard";
import { DriftWorkbenchView } from "./drift/DriftView";
import { isSafeAwsDocUrl } from "./FindingCard";
import {
  filterFindingsBucket,
  isOfficialAwsDocUrl,
  partitionFindings,
  reconcileFiltersForTab,
  resolveEffectiveFindingsTab,
  resolveFindingBadges
} from "./findingPresentation";
import { FindingsWorkbenchView } from "./FindingsView";
import { WaiverManagerPanel } from "./WaiverManagerPanel";

afterEach(() => {
  cleanup();
});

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

function makeG1Api(findings: ArchitectureFinding[]): GovernanceApiPort {
  const base = makeApiStub();
  const openCount = findings.filter((f) => f.status === "open").length;
  const unknownCount = findings.filter((f) => f.status === "unknown").length;
  const bundle: ArchitectureReviewBundle = {
    review: {
      engine_version: "1.0",
      ruleset_version: "aws-wa-guardrails/1.2",
      ruleset_hash: "sha256:g1rules",
      document_id: "doc_g1",
      document_revision: 1,
      topology_fingerprint: "sha256:g1topo",
      strict_guardrails: false,
      guardrail_passed: openCount === 0,
      summary: {
        total_findings: findings.length,
        open_count: openCount,
        unknown_count: unknownCount,
        waived_count: 0,
        expired_waivers_count: 0,
        not_applicable_count: 0,
        blocking_guardrails: 0,
        by_severity: {},
        by_pillar: {}
      },
      findings
    },
    pricing: {
      engine_version: "1.0",
      price_source: "catalog-baseline",
      effective_date: "2026-12-01",
      ttl_days: 30,
      confidence: "medium",
      currency: "USD",
      region: "us-east-1",
      document_id: "doc_g1",
      document_revision: 1,
      topology_fingerprint: "sha256:g1topo",
      line_items: [],
      totals_by_container: {},
      total_monthly_usd_min: 10,
      total_monthly_usd_est: 20,
      total_monthly_usd_max: 30,
      unpriced_node_ids: []
    },
    markdown_report: "# G1 Review"
  };
  return {
    ...base,
    getReview: vi.fn().mockResolvedValue({ document_id: "doc_g1", document_revision: 1, bundle })
  };
}

describe("Wave G1 Findings UX & AWS Authority Badges", () => {
  it("splits Actionable vs Verification Checklist, eliminates double UNKNOWN badges, and wires Set Posture", async () => {
    const actionable: ArchitectureFinding = {
      ...makeFinding("SEC-S3-PUBLIC-001", 1),
      finding_id: "f_open",
      severity: "high",
      status: "open",
      affected_ids: ["s3_public"],
      authority: {
        wa_best_practice_id: "SEC08-BP01",
        security_hub_control_id: "S3.8",
        aws_config_rule_id: "s3-bucket-level-public-access-prohibited",
        aws_doc_url: "https://docs.aws.amazon.com/wellarchitected/latest/security-pillar/sec_protect_data_at_rest.html",
        evaluation_scope: "config_metadata_required"
      }
    };
    const unknownWithDefault: ArchitectureFinding = {
      ...makeFinding("REL-MULTI-AZ-MISSING-001", 2),
      finding_id: "f_unk_default",
      severity: "unknown",
      rule_default_severity: "high",
      status: "unknown",
      affected_ids: ["rds_primary"],
      authority: {
        wa_best_practice_id: "REL10-BP01",
        security_hub_control_id: "RDS.5",
        aws_config_rule_id: "rds-multi-az-support",
        aws_doc_url: "https://docs.aws.amazon.com/wellarchitected/latest/reliability-pillar/rel_fault_isolation.html",
        evaluation_scope: "config_metadata_required"
      }
    };
    const unknownBare: ArchitectureFinding = {
      ...makeFinding("COST-UNKNOWN-PRICING-001", 3),
      finding_id: "f_unk_bare",
      severity: "unknown",
      rule_default_severity: "unknown",
      status: "unknown",
      affected_ids: ["custom_node"]
    };

    const onHighlight = vi.fn();
    const onJump = vi.fn();
    render(
      <FindingsWorkbenchView
        api={makeG1Api([actionable, unknownWithDefault, unknownBare])}
        docId="doc_g1"
        onHighlightAffected={onHighlight}
        onJumpToCanvas={onJump}
      />
    );

    expect(await screen.findByTestId("findings-tab-actionable")).toBeTruthy();
    expect(screen.getByTestId("findings-tab-actionable").textContent).toContain("(1)");
    expect(screen.getByTestId("findings-tab-checklist").textContent).toContain("(2)");

    // Default Actionable tab shows open finding + authority pills, hides checklist items
    expect(screen.getByTestId("finding-card-f_open")).toBeTruthy();
    expect(screen.queryByTestId("finding-card-f_unk_default")).toBeNull();
    const authBox = screen.getByTestId("finding-authority-f_open");
    expect(authBox.textContent).toContain("WA: SEC08-BP01");
    expect(authBox.textContent).toContain("FSBP: S3.8");
    expect(authBox.textContent).toContain("Config: s3-bucket-level-public-access-prohibited");
    const docLink = screen.getByTestId("finding-aws-doc-f_open") as HTMLAnchorElement;
    expect(docLink.href).toContain("https://docs.aws.amazon.com/");
    expect(docLink.target).toBe("_blank");
    expect(docLink.rel).toBe("noopener noreferrer");

    // Switch to Verification Checklist tab
    fireEvent.click(screen.getByTestId("findings-tab-checklist"));
    const cardDefault = screen.getByTestId("finding-card-f_unk_default");
    expect(within(cardDefault).getByTestId("finding-sev-badge-f_unk_default").textContent).toBe("high");
    expect(within(cardDefault).getByTestId("finding-status-badge-f_unk_default").textContent).toBe("NEEDS CONFIG");
    expect(cardDefault.textContent).not.toMatch(/unknown\s*unknown/i);

    // Bare unknown finding omits redundant unknown severity pill completely
    const cardBare = screen.getByTestId("finding-card-f_unk_bare");
    expect(within(cardBare).queryByTestId("finding-sev-badge-f_unk_bare")).toBeNull();
    expect(within(cardBare).getByTestId("finding-status-badge-f_unk_bare").textContent).toBe("NEEDS CONFIG");

    // Set Posture button highlights affected node & jumps to canvas
    fireEvent.click(screen.getByTestId("finding-set-posture-f_unk_default"));
    expect(onHighlight).toHaveBeenCalledWith(["rds_primary"]);
    expect(onJump).toHaveBeenCalledTimes(1);
  });

  it("shows positive empty banner when 0 actionable violations exist and rejects unsafe doc URLs", async () => {
    expect(isSafeAwsDocUrl("https://docs.aws.amazon.com/s3/")).toBe(true);
    expect(isOfficialAwsDocUrl("https://docs.aws.amazon.com/s3/")).toBe(true);
    expect(isSafeAwsDocUrl("javascript:alert(1)")).toBe(false);
    expect(isSafeAwsDocUrl("http://docs.aws.amazon.com/s3/")).toBe(false);
    expect(isSafeAwsDocUrl("https://evil.example.com/docs.aws.amazon.com/")).toBe(false);
    expect(isOfficialAwsDocUrl("https://docs.aws.amazon.com@evil.com/s3/")).toBe(false);
    expect(isOfficialAwsDocUrl("https://docs.aws.amazon.com:8443/s3/")).toBe(false);

    const unknownWithBadUrl: ArchitectureFinding = {
      ...makeFinding("SEC-ENCRYPTION-MISSING-001", 10),
      finding_id: "f_xss",
      severity: "unknown",
      rule_default_severity: "high",
      status: "unknown",
      affected_ids: ["s3_1"],
      authority: {
        wa_best_practice_id: "SEC08-BP02",
        aws_doc_url: "javascript:alert(1)",
        evaluation_scope: "config_metadata_required"
      }
    };

    render(
      <FindingsWorkbenchView
        api={makeG1Api([unknownWithBadUrl])}
        docId="doc_g1"
        onHighlightAffected={vi.fn()}
        onJumpToCanvas={vi.fn()}
      />
    );

    const emptyBanner = await screen.findByTestId("findings-actionable-empty");
    expect(emptyBanner.textContent).toContain("No confirmed violations");

    fireEvent.click(screen.getByTestId("switch-to-checklist-btn"));
    expect(screen.getByTestId("finding-card-f_xss")).toBeTruthy();
    expect(screen.getByTestId("finding-authority-f_xss").textContent).toContain("WA: SEC08-BP02");
    expect(screen.queryByTestId("finding-aws-doc-f_xss")).toBeNull();
    expect(document.querySelectorAll('a[href^="javascript:"]').length).toBe(0);

    // Status filter "unknown" also automatically shows checklist when on actionable tab
    fireEvent.click(screen.getByTestId("findings-tab-actionable"));
    expect(screen.getByTestId("findings-actionable-empty")).toBeTruthy();
    fireEvent.change(screen.getByTestId("findings-filter-status"), { target: { value: "unknown" } });
    expect(screen.getByTestId("finding-card-f_xss")).toBeTruthy();
  });

  it("partitions resolved findings into a filterable tab and hides remediation actions on resolved cards", async () => {
    const resolved = { ...makeFinding("SEC-S3-PUBLIC-001", 88), finding_id: "f_resolved", status: "resolved", autofix_available: true };
    const api = makeG1Api([resolved]);
    render(<FindingsWorkbenchView api={api} docId="doc_g1" onHighlightAffected={vi.fn()} onJumpToCanvas={vi.fn()} />);
    const tab = await screen.findByTestId("findings-tab-resolved");
    expect(tab.textContent).toContain("Verified / Resolved (1)");
    fireEvent.click(tab);
    expect(screen.getByTestId("finding-card-f_resolved")).toBeTruthy();
    expect(screen.getByTestId("finding-status-badge-f_resolved").textContent).toBe("RESOLVED");
    expect(screen.queryByTestId("finding-send-ai-btn-0")).toBeNull();
    expect(screen.queryByTestId("preview-fix-f_resolved")).toBeNull();
    expect(screen.getByRole("button", { name: "Highlight (1)" })).toBeTruthy();
    fireEvent.change(screen.getByTestId("findings-filter-status"), { target: { value: "resolved" } });
    expect(resolveEffectiveFindingsTab("actionable", "resolved", "all")).toBe("resolved");
    expect(screen.getByTestId("finding-card-f_resolved")).toBeTruthy();
  });

  it("collapses unconfigured Workspace Waivers into a quiet Setup toggle and renders full panel when configured", () => {
    const onSetDraft = vi.fn();
    const { rerender } = render(
      <WaiverManagerPanel
        api={makeApiStub()}
        docId="doc_u10"
        docRevision={3}
        snapshot={{ configured: false, default_waivers_file: null, file_exists: false, waivers: [] }}
        draft={null}
        onSetDraft={onSetDraft}
        onMutated={vi.fn()}
        onError={vi.fn()}
      />
    );
    const toggle = screen.getByTestId("waivers-setup-toggle");
    expect(toggle.textContent).toContain("Not configured");
    expect(toggle.textContent).toContain("Setup");
    expect(screen.queryByTestId("waivers-setup-help")).toBeNull();
    fireEvent.click(toggle);
    expect(screen.getByTestId("waivers-setup-help").textContent).toContain("governance.default_waivers_file");

    rerender(
      <WaiverManagerPanel
        api={makeApiStub()}
        docId="doc_u10"
        docRevision={3}
        snapshot={{ configured: true, default_waivers_file: ".prompt2aws/waivers.yaml", file_exists: false, waivers: [] }}
        draft={null}
        onSetDraft={onSetDraft}
        onMutated={vi.fn()}
        onError={vi.fn()}
      />
    );
    expect(screen.queryByTestId("waivers-setup-toggle")).toBeNull();
    expect(screen.getByTestId("workspace-waivers-panel").textContent).toContain(".prompt2aws/waivers.yaml");
    expect(screen.getByTestId("workspace-waivers-panel").textContent).toContain("0 configured");
  });

  it("shows live source badge and keeps design-time source quiet", () => {
    const live = { ...makeFinding("SEC-LIVE-1", 89), finding_id: "f_live", source: "aws_security_hub" };
    expect(resolveFindingBadges(live).sourceLabel).toBe("AWS Security Hub");
    render(<FindingCard finding={live} idx={0} autofixBusy={false} waiversSnap={null} onPreviewAutofix={vi.fn()} onHighlightAffected={vi.fn()} onJumpToCanvas={vi.fn()} onSetWaiverDraft={vi.fn()} />);
    expect(screen.getByTestId("finding-source-badge-f_live").textContent).toBe("AWS Security Hub");
    cleanup();
    expect(resolveFindingBadges(makeFinding("SEC-DT-1", 90)).sourceLabel).toBeNull();
  });

  it("renders collapsed Live AWS governance bar by default", () => {
    const api = makeApiStub();
    api.reviewAwsLive = vi.fn();
    render(<AwsLiveGovernancePanel api={api} docId="doc_u10" onReconciledReview={vi.fn()} />);
    expect(screen.getByTestId("aws-live-toggle-btn").textContent).toContain("Configure");
    expect(screen.queryByTestId("aws-live-run-review")).toBeNull();
    fireEvent.click(screen.getByTestId("aws-live-toggle-btn"));
    expect(screen.getByTestId("aws-live-run-review")).toBeTruthy();
  });

  it("partitions, filters, and resolves finding badges purely without double UNKNOWN", () => {
    const openF = makeFinding("SEC-APIGW-AUTH-001", 1);
    const unkF: ArchitectureFinding = {
      ...makeFinding("REL-MULTI-AZ-MISSING-001", 2),
      severity: "unknown",
      rule_default_severity: "unknown",
      status: "unknown"
    };
    const { actionable, checklist, pillars } = partitionFindings([openF, unkF]);
    expect(actionable).toHaveLength(1);
    expect(checklist).toHaveLength(1);
    expect(pillars).toEqual(["security", "reliability"]);
    expect(reconcileFiltersForTab("actionable", "unknown", "unknown")).toEqual({
      statusFilter: "all",
      sevFilter: "all"
    });
    expect(
      filterFindingsBucket(checklist, { severity: "all", pillar: "reliability", status: "all", autofixOnly: false })
    ).toHaveLength(1);
    const badges = resolveFindingBadges(unkF);
    expect(badges.severityLabel).toBeNull();
    expect(badges.statusLabel).toBe("NEEDS CONFIG");
  });

  it("renders WA summary, unmapped list, rejects XSS URLs, forwards budget/strict, and restores live cache", async () => {
    const offlineBundle = (await makeG1Api([]).getReview("doc_g1")).bundle;
    const liveBundle: LiveGovernanceReviewBundle = {
      offline: offlineBundle,
      live: {
        region: "us-east-1",
        source_reports: {},
        findings: [],
        compliance_items: [],
        wa_summary: {
          workload_id: "wl_1", lens_alias: "WA", high_risk_count: 1, medium_risk_count: 1, none_risk_count: 0, unanswered_count: 2,
          improvements: [{ question_id: "q1", question_title: "MFA enabled", pillar_id: "security", risk: "HIGH", improvement_plan_url: "https://docs.aws.amazon.com/wa/" }]
        },
        partial_failures: [],
        truncated_at_limit: false
      },
      reconciled_review: offlineBundle.review,
      node_matches: [],
      unmapped_findings: [{ source: "aws_security_hub", finding_id: "u1", title: "Open SG", description: "Public ingress", severity: "high", status: "open", resource_id: "sg-1", control_id: "EC2.1", remediation_url: "javascript:alert(1)" }]
    };
    const api = makeApiStub();
    api.reviewAwsLive = vi.fn().mockResolvedValue({ document_id: "doc_u10", document_revision: 3, bundle: liveBundle });
    const onCache = vi.fn();
    render(<AwsLiveGovernancePanel api={api} docId="doc_u10" budget="500" strict={true} cachedLiveResult={liveBundle} onReconciledReview={vi.fn()} />);
    const summary = screen.getByTestId("aws-live-wa-summary");
    expect(summary.textContent).toContain("MFA enabled");
    expect(summary.textContent).toContain("High 1");
    const unmapped = screen.getByTestId("aws-live-unmapped-list");
    expect(unmapped.textContent).toContain("Open SG");
    expect(unmapped.querySelectorAll('a[href^="javascript:"]').length).toBe(0);
    fireEvent.click(screen.getByTestId("aws-live-run-review"));
    await waitFor(() => expect(api.reviewAwsLive).toHaveBeenCalled());
    const call = (api.reviewAwsLive as ReturnType<typeof vi.fn>).mock.calls[0][1];
    expect(call.budget).toBe(500);
    expect(call.strict).toBe(true);
    expect(onCache).not.toHaveBeenCalled();
  });

  it("dismisses AwsLiveGovernancePanel error banner via its close button", async () => {
    const api = makeApiStub();
    api.reviewAwsLive = vi.fn().mockRejectedValue(new Error("STS expired"));
    render(<AwsLiveGovernancePanel api={api} docId="doc_u10" onReconciledReview={vi.fn()} />);
    fireEvent.click(screen.getByTestId("aws-live-toggle-btn"));
    fireEvent.click(screen.getByTestId("aws-live-run-review"));
    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toContain("STS expired");
    fireEvent.click(within(alert).getByRole("button", { name: "Dismiss notification" }));
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("switches from resolved status filter back to Actionable Findings and resets the filter", async () => {
    const openF = { ...makeFinding("SEC-S3-PUBLIC-001", 70), finding_id: "f_open_70", status: "open" };
    const resolvedF = { ...makeFinding("SEC-S3-PUBLIC-001", 71), finding_id: "f_resolved_71", status: "resolved" };
    render(
      <FindingsWorkbenchView
        api={makeG1Api([openF, resolvedF])}
        docId="doc_g1"
        onHighlightAffected={vi.fn()}
        onJumpToCanvas={vi.fn()}
      />
    );

    expect(await screen.findByTestId("finding-card-f_open_70")).toBeTruthy();
    fireEvent.change(screen.getByTestId("findings-filter-status"), { target: { value: "resolved" } });
    expect(screen.getByTestId("finding-card-f_resolved_71")).toBeTruthy();
    expect(screen.queryByTestId("finding-card-f_open_70")).toBeNull();

    fireEvent.click(screen.getByTestId("findings-tab-actionable"));
    expect((screen.getByTestId("findings-filter-status") as HTMLSelectElement).value).toBe("all");
    expect(screen.getByTestId("finding-card-f_open_70")).toBeTruthy();
    expect(screen.queryByTestId("finding-card-f_resolved_71")).toBeNull();
  });

  it("clears stale liveResult when Re-evaluate fetches a fresh offline review", async () => {
    const offlineBundle = (await makeG1Api([]).getReview("doc_g1")).bundle;
    const liveBundle: LiveGovernanceReviewBundle = {
      offline: offlineBundle,
      live: {
        region: "us-east-1",
        source_reports: {},
        findings: [],
        compliance_items: [],
        wa_summary: {
          workload_id: "wl_1", lens_alias: "WA", high_risk_count: 0, medium_risk_count: 0, none_risk_count: 0, unanswered_count: 0,
          improvements: []
        },
        partial_failures: [],
        truncated_at_limit: false
      },
      reconciled_review: offlineBundle.review,
      node_matches: [],
      unmapped_findings: []
    };
    const api = makeApiStub();
    api.reviewAwsLive = vi.fn();
    render(
      <FindingsWorkbenchView
        api={api}
        docId="doc_u10"
        cachedReview={{ key: "doc_u10:0::false", bundle: offlineBundle, hclReport: null, liveResult: liveBundle }}
        onHighlightAffected={vi.fn()}
        onJumpToCanvas={vi.fn()}
      />
    );

    expect(screen.getByTestId("aws-live-wa-summary")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: /Re-evaluate/i }));
    await waitFor(() => expect(api.getReview).toHaveBeenCalledTimes(1));
    await waitFor(() => expect(screen.queryByTestId("aws-live-wa-summary")).toBeNull());
  });

  it("blocks invalid characters on Findings budget input and forwards multi-page page_id", async () => {
    const bundle = (await makeG1Api([]).getReview("doc_g1")).bundle;
    const api = makeApiStub();
    api.getReview = vi.fn().mockResolvedValue({ document_id: "doc_mp", document_revision: 1, bundle });
    api.validateIac = vi.fn().mockResolvedValue({
      document_id: "doc_mp",
      files_validated: 4,
      report: {
        valid: true,
        files_validated: ["main.tf"],
        resource_addresses: [],
        diagnostics: []
      }
    });
    api.reviewAwsLive = vi.fn().mockResolvedValue({
      document_id: "doc_mp",
      document_revision: 1,
      bundle: {
        offline: bundle,
        live: {
          region: "us-east-1",
          source_reports: {},
          findings: [],
          compliance_items: [],
          partial_failures: [],
          truncated_at_limit: false
        },
        reconciled_review: bundle.review,
        node_matches: [],
        unmapped_findings: []
      }
    });
    const multiPageDoc = {
      schema_version: 1,
      document_revision: 1,
      meta: { id: "doc_mp", title: "Multi Page" },
      pages: [
        { id: "page_1", name: "Ingress", topology: { containers: [], nodes: [], edges: [] }, layout_overrides: {} },
        { id: "page_2", name: "Data", topology: { containers: [], nodes: [], edges: [] }, layout_overrides: {} }
      ]
    } as any;
    const onSelectPage = vi.fn();

    render(
      <FindingsWorkbenchView
        api={api}
        docId="doc_mp"
        docRevision={1}
        activePageId="page_2"
        document={multiPageDoc}
        onSelectPage={onSelectPage}
        onHighlightAffected={vi.fn()}
        onJumpToCanvas={vi.fn()}
      />
    );

    await waitFor(() =>
      expect(api.getReview).toHaveBeenCalledWith("doc_mp", expect.objectContaining({ pageId: "page_2" }))
    );
    expect(api.validateIac).toHaveBeenCalledWith("doc_mp", undefined, "page_2");

    const budgetInput = screen.getByTestId("findings-budget-input") as HTMLInputElement;
    const plusEvt = new KeyboardEvent("keydown", { key: "+", bubbles: true, cancelable: true });
    budgetInput.dispatchEvent(plusEvt);
    expect(plusEvt.defaultPrevented).toBe(true);
    const eEvt = new KeyboardEvent("keydown", { key: "e", bubbles: true, cancelable: true });
    budgetInput.dispatchEvent(eEvt);
    expect(eEvt.defaultPrevented).toBe(true);
    const dashEvt = new KeyboardEvent("keydown", { key: "-", bubbles: true, cancelable: true });
    budgetInput.dispatchEvent(dashEvt);
    expect(dashEvt.defaultPrevented).toBe(true);
    fireEvent.change(budgetInput, { target: { value: "-abc12.5x.3" } });
    expect(budgetInput.value).toBe("12.53");

    // Switch to All Pages scope -> page_id omitted
    fireEvent.change(screen.getByTestId("findings-page-select"), { target: { value: "" } });
    await waitFor(() =>
      expect(api.getReview).toHaveBeenLastCalledWith(
        "doc_mp",
        expect.not.objectContaining({ pageId: expect.anything() })
      )
    );

    // In All Pages mode, live review omits page_id; switching back to page_1 forwards page_id and calls onSelectPage
    fireEvent.change(screen.getByTestId("findings-page-select"), { target: { value: "page_1" } });
    expect(onSelectPage).toHaveBeenCalledWith("page_1");
    await waitFor(() =>
      expect(api.getReview).toHaveBeenLastCalledWith("doc_mp", expect.objectContaining({ pageId: "page_1" }))
    );
    fireEvent.click(screen.getByTestId("aws-live-toggle-btn"));
    fireEvent.click(screen.getByTestId("aws-live-run-review"));
    await waitFor(() => expect(api.reviewAwsLive).toHaveBeenCalledWith("doc_mp", expect.objectContaining({ page_id: "page_1" })));
  });

  it("offers View All Pages shortcut when checklist is empty on scoped page and switches owner page on Send to AI in All Pages mode", async () => {
    const findingOnPage1: ArchitectureFinding = {
      ...makeFinding("SEC-S3-PUBLIC-001", 91),
      finding_id: "f_p1",
      status: "unknown",
      severity: "unknown",
      affected_ids: ["node_p1"]
    };
    const bundlePage1 = {
      review: {
        ...(await makeG1Api([]).getReview("doc_mp2")).bundle.review,
        findings: [findingOnPage1]
      },
      pricing: (await makeG1Api([]).getReview("doc_mp2")).bundle.pricing,
      budget_evaluation: (await makeG1Api([]).getReview("doc_mp2")).bundle.budget_evaluation,
      markdown_report: ""
    };
    const bundleEmpty = {
      ...bundlePage1,
      review: { ...bundlePage1.review, findings: [] }
    };
    const api = makeApiStub();
    api.getReview = vi.fn().mockImplementation((_id: string, opts?: { pageId?: string }) =>
      Promise.resolve({
        document_id: "doc_mp2",
        document_revision: 1,
        bundle: opts?.pageId === "page_2" ? bundleEmpty : bundlePage1
      })
    );
    api.validateIac = vi.fn().mockResolvedValue({
      document_id: "doc_mp2",
      files_validated: 1,
      report: { valid: true, files_validated: ["main.tf"], resource_addresses: [], diagnostics: [] }
    });
    api.reviewAwsLive = vi.fn().mockResolvedValue({
      document_id: "doc_mp2",
      document_revision: 1,
      bundle: {
        offline: bundlePage1,
        live: { region: "us-east-1", source_reports: {}, findings: [], compliance_items: [], partial_failures: [], truncated_at_limit: false },
        reconciled_review: bundlePage1.review,
        node_matches: [],
        unmapped_findings: []
      }
    });
    const multiPageDoc = {
      schema_version: 1,
      document_revision: 1,
      meta: { id: "doc_mp2", title: "Multi Page 2" },
      pages: [
        { id: "page_1", name: "Main", topology: { containers: [], nodes: [{ id: "node_p1", kind: "aws_service", label: "S3" }], edges: [] }, layout_overrides: {} },
        { id: "page_2", name: "Blank", topology: { containers: [], nodes: [], edges: [] }, layout_overrides: {} }
      ]
    } as any;
    const onSelectPage = vi.fn();
    const onSendAi = vi.fn();

    render(
      <FindingsWorkbenchView
        api={api}
        docId="doc_mp2"
        docRevision={1}
        activePageId="page_2"
        document={multiPageDoc}
        onSelectPage={onSelectPage}
        onHighlightAffected={vi.fn()}
        onJumpToCanvas={vi.fn()}
        onSendFindingToAi={onSendAi}
      />
    );

    await waitFor(() => expect(api.getReview).toHaveBeenCalledWith("doc_mp2", expect.objectContaining({ pageId: "page_2" })));
    fireEvent.click(screen.getByTestId("findings-tab-checklist"));
    const allBtn = await screen.findByTestId("findings-scope-all-pages-btn");
    expect(allBtn.textContent).toContain("View All Pages (2)");
    fireEvent.click(allBtn);
    await waitFor(() =>
      expect(api.getReview).toHaveBeenLastCalledWith(
        "doc_mp2",
        expect.not.objectContaining({ pageId: expect.anything() })
      )
    );
    fireEvent.click(screen.getByTestId("findings-tab-checklist"));
    const sendBtn = await screen.findByTestId("finding-send-ai-btn-0");
    fireEvent.click(sendBtn);
    expect(onSelectPage).toHaveBeenCalledWith("page_1");
    expect(onSendAi).toHaveBeenCalledWith(expect.stringContaining("Fix Well-Architected finding"), ["node_p1"]);
  });
});
