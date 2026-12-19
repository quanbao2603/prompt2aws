//! Wave P2.5 Vitest tests for `PricingView` (Live toggle, Workload preset, Sync, dynamic catalog hints, formula, CSV).

import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import type { DocumentApiPort, WorkbenchApiPort } from "../../api/client";
import type { ArchitectureDocument, LivePricingResponse, PricingReport } from "../../api/types";
import { PricingWorkbenchView } from "./PricingView";

const DOC: ArchitectureDocument = {
  schema_version: 1,
  spec_revision: "1.2",
  document_revision: 2,
  meta: { id: "doc_p2", title: "Pricing P2" },
  pages: [
    {
      id: "page_main",
      name: "Main",
      topology: { containers: [], nodes: [], edges: [] },
      layout_overrides: []
    }
  ]
} as unknown as ArchitectureDocument;

const BASE_REPORT: PricingReport = {
  engine_version: "p2a-pricing/1",
  price_source: "embedded_official_snapshot:2026-12-01",
  effective_date: "2026-12-01",
  ttl_days: 30,
  confidence: "high",
  currency: "USD",
  region: "us-east-1",
  document_id: "doc_p2",
  document_revision: 2,
  topology_fingerprint: "sha256:topo",
  line_items: [
    {
      node_id: "ec2_1",
      label: "App EC2",
      service_key: "amazon-ec2",
      sku: "t3.medium",
      quantity: 1,
      unit_monthly_usd: 35,
      monthly_usd_min: 30,
      monthly_usd_est: 35,
      monthly_usd_max: 40,
      assumption: "t3.medium baseline",
      price_basis: "embedded_official_snapshot",
      billing_unit: "Hrs",
      formula_breakdown: "amazon-ec2 (us-east-1) base $35.00/mo x qty 1.00"
    }
  ],
  totals_by_container: {},
  total_monthly_usd_min: 30,
  total_monthly_usd_est: 35,
  total_monthly_usd_max: 40,
  unpriced_node_ids: []
};

const LIVE_REPORT: PricingReport = {
  ...BASE_REPORT,
  price_source: "online_pricing:aws_live",
  line_items: [
    {
      ...BASE_REPORT.line_items[0],
      sku: "SKU_LIVE_EC2",
      monthly_usd_est: 30.37,
      price_basis: "aws_live_api",
      formula_breakdown: "Live API AmazonEC2 ($0.0416/Hrs) x qty 1.00"
    }
  ],
  total_monthly_usd_est: 30.37
};

const LIVE_RESPONSE: LivePricingResponse = {
  pricing: LIVE_REPORT,
  live_quoted_nodes: ["ec2_1"],
  fallback_nodes: []
};

describe("PricingWorkbenchView Wave P1/P2 features", () => {
  afterEach(() => {
    cleanup();
  });

  it("loads dynamic catalog SKU hints, shows basis + formula, and supports workload preset + sync", async () => {
    const getPricingCatalog = vi.fn().mockResolvedValue({
      publication_date: "2026-12-01",
      price_table_hash: "sha256:abc",
      regions: ["us-east-1"],
      sku_hints: { "amazon-ec2": ["t4g.micro", "t3.medium"] },
      snapshot_source: "embedded_official_snapshot:2026-12-01"
    });
    const getPricingReport = vi.fn().mockResolvedValue(BASE_REPORT);
    const syncOfficialPricing = vi.fn().mockResolvedValue({
      publication_date: "2026-12-15",
      regions: ["us-east-1"],
      service_count: 14,
      sku_count: 42,
      content_hash: "sha256:sync",
      snapshot_path_redacted: "~/.prompt2aws/pricing/aws-pricing.generated.json"
    });
    const estimatePricingLive = vi.fn().mockResolvedValue(LIVE_RESPONSE);

    const api: WorkbenchApiPort = {
      getTerraformBundle: vi.fn(),
      getIacBundle: vi.fn(),
      downloadIacBundleZip: vi.fn(),
      getPricingReport,
      estimatePricingWhatIf: vi.fn(),
      getPricingCatalog,
      estimatePricingLive,
      syncOfficialPricing,
      runSimulation: vi.fn(),
      getDiscoveryTargets: vi.fn().mockResolvedValue({
        api_version: "v1",
        targets: [],
        aws_profiles: ["prod-ro"],
        credential_source: "profile",
        redacted_status: "ok"
      }),
      runDiscoveryPreview: vi.fn(),
      listMcpProposals: vi.fn(),
      previewMcpProposal: vi.fn(),
      decideMcpProposal: vi.fn()
    } as unknown as WorkbenchApiPort & Partial<Pick<DocumentApiPort, "applyTopologyPatch">>;

    render(<PricingWorkbenchView api={api} docId="doc_p2" activePageId="page_main" document={DOC} />);
    await waitFor(() => expect(screen.getByTestId("pricing-basis-ec2_1")).toBeTruthy());
    expect(screen.getByTestId("pricing-basis-ec2_1").textContent).toBe("Official");
    expect(screen.getByText(/base \$35\.00\/mo/)).toBeTruthy();

    // Dynamic catalog hints populate datalist option
    await waitFor(() => expect(getPricingCatalog).toHaveBeenCalledTimes(1));
    const skuInput = screen.getByTestId("pricing-sku-ec2_1");
    await waitFor(() => expect(skuInput.getAttribute("placeholder")).toBe("t4g.micro"));

    // Workload preset change triggers offline pricing refresh with new preset
    fireEvent.change(screen.getByTestId("pricing-workload-select"), { target: { value: "dev_mvp" } });
    await waitFor(() =>
      expect(getPricingReport).toHaveBeenCalledWith(
        "doc_p2",
        expect.objectContaining({ workloadPreset: "dev_mvp" })
      )
    );

    // Sync Prices defaults to the active document scope (and keeps notice after refresh)
    const reportCalls = getPricingReport.mock.calls.length;
    syncOfficialPricing.mockResolvedValueOnce({
      publication_date: "2026-12-16",
      regions: ["us-east-1"],
      service_count: 14,
      sku_count: 42,
      content_hash: "sha256:sync2",
      snapshot_path_redacted: "~/.prompt2aws/pricing/aws-pricing.generated.json",
      warnings: ["AmazonEC2 partial"],
      failed_services: ["AmazonECS"]
    });
    fireEvent.click(screen.getByTestId("pricing-sync-btn"));
    await waitFor(() => expect(syncOfficialPricing).toHaveBeenLastCalledWith({ regions: ["us-east-1"], document_id: "doc_p2" }));
    await waitFor(() => expect(getPricingReport.mock.calls.length).toBeGreaterThan(reportCalls));
    await waitFor(() => {
      const text = screen.getByTestId("pricing-notice").textContent ?? "";
      expect(text).toContain("Synced 42 SKUs");
      expect(text).toContain("AmazonEC2 partial");
      expect(text).toContain("failed: AmazonECS");
    });

    // Sync All explicitly syncs all services without a document scope
    const syncCalls = syncOfficialPricing.mock.calls.length;
    fireEvent.click(screen.getByTestId("pricing-sync-all-btn"));
    await waitFor(() => expect(syncOfficialPricing.mock.calls.length).toBeGreaterThan(syncCalls));
    expect(syncOfficialPricing).toHaveBeenLastCalledWith({ regions: ["us-east-1"] });
    expect(getPricingReport).toHaveBeenLastCalledWith(
      "doc_p2",
      expect.objectContaining({ region: "us-east-1", workloadPreset: "dev_mvp" })
    );
  });

  it("switches to Live AWS mode with profile selection and Force Refresh", async () => {
    const getPricingReport = vi.fn().mockResolvedValue(BASE_REPORT);
    const estimatePricingLive = vi.fn().mockResolvedValue(LIVE_RESPONSE);

    const api: WorkbenchApiPort = {
      getTerraformBundle: vi.fn(),
      getIacBundle: vi.fn(),
      downloadIacBundleZip: vi.fn(),
      getPricingReport,
      estimatePricingWhatIf: vi.fn(),
      estimatePricingLive,
      runSimulation: vi.fn(),
      getDiscoveryTargets: vi.fn().mockResolvedValue({
        api_version: "v1",
        targets: [],
        aws_profiles: ["prod-ro"],
        credential_source: "profile",
        redacted_status: "ok"
      }),
      runDiscoveryPreview: vi.fn(),
      listMcpProposals: vi.fn(),
      previewMcpProposal: vi.fn(),
      decideMcpProposal: vi.fn()
    } as unknown as WorkbenchApiPort & Partial<Pick<DocumentApiPort, "applyTopologyPatch">>;

    render(<PricingWorkbenchView api={api} docId="doc_p2" activePageId="page_main" document={DOC} />);
    await waitFor(() => expect(screen.getByTestId("pricing-qty-ec2_1")).toBeTruthy());

    fireEvent.change(screen.getByTestId("pricing-mode-toggle"), { target: { value: "live" } });
    await waitFor(() => expect(screen.getByTestId("pricing-profile-select")).toBeTruthy());
    await waitFor(() =>
      expect(estimatePricingLive).toHaveBeenCalledWith(
        "doc_p2",
        expect.objectContaining({ workload_preset: "production" })
      )
    );
    await waitFor(() => expect(screen.getByTestId("pricing-live-meta").textContent).toContain("Live 1"));
    expect(screen.getByTestId("pricing-basis-ec2_1").textContent).toBe("Live API");

    fireEvent.change(screen.getByTestId("pricing-profile-select"), { target: { value: "prod-ro" } });
    await waitFor(() =>
      expect(estimatePricingLive).toHaveBeenCalledWith(
        "doc_p2",
        expect.objectContaining({ profile: "prod-ro" })
      )
    );

    const prevCalls = estimatePricingLive.mock.calls.length;
    fireEvent.click(screen.getByTestId("pricing-force-refresh-btn"));
    await waitFor(() =>
      expect(estimatePricingLive.mock.calls.length).toBeGreaterThan(prevCalls)
    );
    expect(estimatePricingLive).toHaveBeenLastCalledWith(
      "doc_p2",
      expect.objectContaining({ profile: "prod-ro", force_refresh: true })
    );
  });
});
