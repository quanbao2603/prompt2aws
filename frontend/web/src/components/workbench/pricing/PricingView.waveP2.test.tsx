//! Wave P2.5 Vitest tests for `PricingView` (Live toggle, Workload preset, Sync, dynamic catalog hints, formula, CSV).

import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import type { DocumentApiPort, WorkbenchApiPort } from "../../../api/client";
import type { ArchitectureDocument, LivePricingResponse, PricingReport } from "../../../api/types";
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
    expect(screen.getByTestId("pricing-basis-ec2_1").textContent).toBe("Baseline");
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
    expect(screen.getByTestId("pricing-sync-btn").getAttribute("title")).toContain("AWS bulk prices");
    expect(screen.queryByTestId("pricing-sync-all-btn")).toBeNull();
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

const BULK_REPORT: PricingReport = {
  ...BASE_REPORT,
  price_source: "offline_bulk_snapshot:2026-12-15",
  line_items: [{ ...BASE_REPORT.line_items[0], price_basis: "aws_bulk_snapshot", formula_breakdown: "amazon-ec2 (us-east-1) AWS Bulk $0.0416/hr x 730h x qty 1.00" }]
};

function autoSyncApi(overrides: Record<string, unknown>) {
  return {
    getTerraformBundle: vi.fn(),
    getIacBundle: vi.fn(),
    downloadIacBundleZip: vi.fn(),
    estimatePricingWhatIf: vi.fn(),
    runSimulation: vi.fn(),
    getDiscoveryTargets: vi.fn().mockResolvedValue({ api_version: "v1", targets: [], aws_profiles: [], credential_source: "profile", redacted_status: "ok" }),
    runDiscoveryPreview: vi.fn(),
    listMcpProposals: vi.fn(),
    previewMcpProposal: vi.fn(),
    decideMcpProposal: vi.fn(),
    ...overrides
  } as unknown as WorkbenchApiPort & Partial<Pick<DocumentApiPort, "applyTopologyPatch">>;
}

describe("PricingWorkbenchView non-blocking AWS auto-sync", () => {
  afterEach(() => {
    cleanup();
  });

  it("auto-syncs once on open with only_missing and refreshes to the AWS Bulk badge without disabling controls", async () => {
    const getPricingReport = vi.fn().mockResolvedValueOnce(BASE_REPORT).mockResolvedValue(BULK_REPORT);
    const syncOfficialPricing = vi.fn().mockResolvedValue({
      publication_date: "2026-12-15",
      regions: ["us-east-1"],
      service_count: 1,
      sku_count: 1,
      content_hash: "sha256:auto",
      snapshot_path_redacted: "~/.prompt2aws/pricing/aws-pricing.generated.json",
      unchanged: false
    });
    const api = autoSyncApi({ getPricingReport, syncOfficialPricing, getPricingCatalog: vi.fn().mockResolvedValue({ publication_date: "2026-12-01", price_table_hash: "h", regions: [], sku_hints: {}, snapshot_source: "x" }) });

    render(<PricingWorkbenchView api={api} docId="doc_p2" activePageId="page_main" document={DOC} />);
    await waitFor(() => expect(syncOfficialPricing).toHaveBeenCalledTimes(1));
    expect(syncOfficialPricing).toHaveBeenCalledWith({ regions: ["us-east-1"], document_id: "doc_p2", only_missing: true });
    expect((screen.getByTestId("pricing-workload-select") as HTMLSelectElement).disabled).toBe(false);
    await waitFor(() => expect(screen.getByTestId("pricing-basis-ec2_1").textContent).toBe("AWS Bulk"));
    expect(syncOfficialPricing).toHaveBeenCalledTimes(1);
  });

  it("does not auto-sync when every priced line already comes from the AWS bulk snapshot or free tier", async () => {
    const syncOfficialPricing = vi.fn();
    const api = autoSyncApi({ getPricingReport: vi.fn().mockResolvedValue(BULK_REPORT), syncOfficialPricing });

    render(<PricingWorkbenchView api={api} docId="doc_p2" activePageId="page_main" document={DOC} />);
    await waitFor(() => expect(screen.getByTestId("pricing-basis-ec2_1")).toBeTruthy());
    expect(syncOfficialPricing).not.toHaveBeenCalled();
    expect(screen.queryByTestId("pricing-autosync-status")).toBeNull();
  });

  it("degrades silently to the Offline baseline pill on sync failure without an error banner or retry loop", async () => {
    const syncOfficialPricing = vi.fn().mockRejectedValue(new Error("network down"));
    const api = autoSyncApi({ getPricingReport: vi.fn().mockResolvedValue(BASE_REPORT), syncOfficialPricing });

    render(<PricingWorkbenchView api={api} docId="doc_p2" activePageId="page_main" document={DOC} />);
    await waitFor(() => expect(screen.getByTestId("pricing-autosync-status").textContent).toBe("Offline baseline"));
    expect(screen.queryByText(/network down/)).toBeNull();
    expect(syncOfficialPricing).toHaveBeenCalledTimes(1);
  });

  it("notifies onPricingSynced on auto-sync and manual Sync Prices only when snapshot changes", async () => {
    const onPricingSynced = vi.fn();
    const getPricingReport = vi.fn().mockResolvedValueOnce(BASE_REPORT).mockResolvedValue(BULK_REPORT);
    const syncOfficialPricing = vi
      .fn()
      .mockResolvedValueOnce({
        publication_date: "2026-12-15",
        regions: ["us-east-1"],
        service_count: 1,
        sku_count: 1,
        content_hash: "sha256:a",
        snapshot_path_redacted: "p",
        unchanged: false
      })
      .mockResolvedValueOnce({
        publication_date: "2026-12-15",
        regions: ["us-east-1"],
        service_count: 1,
        sku_count: 1,
        content_hash: "sha256:b",
        snapshot_path_redacted: "p",
        unchanged: true
      })
      .mockResolvedValueOnce({
        publication_date: "2026-12-16",
        regions: ["us-east-1"],
        service_count: 1,
        sku_count: 1,
        content_hash: "sha256:c",
        snapshot_path_redacted: "p",
        unchanged: false
      });
    const api = autoSyncApi({
      getPricingReport,
      syncOfficialPricing,
      getPricingCatalog: vi.fn().mockResolvedValue({ publication_date: "2026-12-01", price_table_hash: "h", regions: [], sku_hints: {}, snapshot_source: "x" })
    });

    render(<PricingWorkbenchView api={api} docId="doc_p2" activePageId="page_main" document={DOC} onPricingSynced={onPricingSynced} />);
    await waitFor(() => expect(onPricingSynced).toHaveBeenCalledTimes(1));

    // Manual sync with unchanged=true does not invalidate findings cache
    fireEvent.click(screen.getByTestId("pricing-sync-btn"));
    await waitFor(() => expect(syncOfficialPricing).toHaveBeenCalledTimes(2));
    await waitFor(() => expect(screen.getByTestId("pricing-notice")).toBeTruthy());
    expect(onPricingSynced).toHaveBeenCalledTimes(1);

    // Manual sync with unchanged=false invalidates findings cache
    fireEvent.click(screen.getByTestId("pricing-sync-btn"));
    await waitFor(() => expect(onPricingSynced).toHaveBeenCalledTimes(2));
  });

  it("includes mode and profile in pricing cache key so cached offline report never masks Live AWS fetch", async () => {
    const getPricingReport = vi.fn().mockResolvedValue(BASE_REPORT);
    const estimatePricingLive = vi.fn().mockResolvedValue(LIVE_RESPONSE);
    const api = autoSyncApi({
      getPricingReport,
      estimatePricingLive,
      getDiscoveryTargets: vi.fn().mockResolvedValue({
        api_version: "v1",
        targets: [],
        aws_profiles: ["prod-ro"],
        credential_source: "profile",
        redacted_status: "ok"
      })
    });

    render(
      <PricingWorkbenchView
        api={api}
        docId="doc_p2"
        activePageId="page_main"
        document={DOC}
        cachedPricing={{ key: "doc_p2:2:offline::us-east-1:page_main::production", report: BASE_REPORT }}
      />
    );
    await waitFor(() => expect(screen.getByTestId("pricing-qty-ec2_1")).toBeTruthy());
    expect(getPricingReport).not.toHaveBeenCalled();
    expect(estimatePricingLive).not.toHaveBeenCalled();

    // Switching to Live AWS mismatches the offline cache key and fetches Live AWS immediately
    fireEvent.change(screen.getByTestId("pricing-mode-toggle"), { target: { value: "live" } });
    await waitFor(() => expect(estimatePricingLive).toHaveBeenCalledTimes(1));
    expect(estimatePricingLive).toHaveBeenCalledWith("doc_p2", expect.objectContaining({ region: "us-east-1" }));

    // Changing AWS profile mismatches the live cache key and re-fetches with the selected profile
    await waitFor(() => expect(screen.getByTestId("pricing-profile-select")).toBeTruthy());
    fireEvent.change(screen.getByTestId("pricing-profile-select"), { target: { value: "prod-ro" } });
    await waitFor(() =>
      expect(estimatePricingLive).toHaveBeenLastCalledWith("doc_p2", expect.objectContaining({ profile: "prod-ro" }))
    );
  });

  it("debounces rapid budget input edits for 300ms and queries only the final value", async () => {
    const getPricingReport = vi.fn().mockResolvedValue(BULK_REPORT);
    const api = autoSyncApi({ getPricingReport });

    render(<PricingWorkbenchView api={api} docId="doc_p2" activePageId="page_main" document={DOC} />);
    await waitFor(() => expect(getPricingReport).toHaveBeenCalledTimes(1));

    const budgetInput = screen.getByTestId("pricing-budget-input");
    fireEvent.change(budgetInput, { target: { value: "5" } });
    fireEvent.change(budgetInput, { target: { value: "50" } });
    fireEvent.change(budgetInput, { target: { value: "500" } });

    await waitFor(() =>
      expect(getPricingReport).toHaveBeenCalledWith("doc_p2", expect.objectContaining({ budget: 500 }))
    );
    expect(getPricingReport.mock.calls.some(([, p]) => p.budget === 5)).toBe(false);
    expect(getPricingReport.mock.calls.some(([, p]) => p.budget === 50)).toBe(false);
    expect(getPricingReport).toHaveBeenCalledTimes(2);
  });

  it("sends only quantity override and preserves unsaved Bulk SKU when editing Qty alone", async () => {
    const bulkReport: PricingReport = {
      ...BASE_REPORT,
      price_source: "offline_bulk_snapshot:2026-12-15",
      line_items: [
        {
          ...BASE_REPORT.line_items[0],
          node_id: "cw_logs",
          label: "CloudWatch Logs",
          service_key: "cloudwatch",
          sku: "9V7WF4UJYPUBZH76",
          quantity: 1,
          price_basis: "aws_bulk_snapshot",
          formula_breakdown: "cloudwatch (us-east-1) AWS Bulk $0.0069/hr x 730h x qty 1.00"
        }
      ]
    };
    const getPricingReport = vi.fn().mockResolvedValue(bulkReport);
    const estimatePricingWhatIf = vi.fn().mockResolvedValue({
      ...bulkReport,
      line_items: [{ ...bulkReport.line_items[0], quantity: 2, monthly_usd_est: 10.08 }],
      total_monthly_usd_est: 10.08
    });
    const applyTopologyPatch = vi.fn().mockResolvedValue({});
    const api = autoSyncApi({ getPricingReport, estimatePricingWhatIf, applyTopologyPatch });

    render(<PricingWorkbenchView api={api} docId="doc_p2" activePageId="page_main" document={DOC} />);
    const qtyInput = await screen.findByTestId("pricing-qty-cw_logs");
    fireEvent.change(qtyInput, { target: { value: "2" } });

    fireEvent.click(screen.getByTestId("pricing-recalc-btn"));
    await waitFor(() =>
      expect(estimatePricingWhatIf).toHaveBeenCalledWith(
        "doc_p2",
        expect.objectContaining({ overrides: { cw_logs: { quantity: 2 } } })
      )
    );

    fireEvent.click(screen.getByTestId("pricing-save-cw_logs"));
    await waitFor(() => expect(applyTopologyPatch).toHaveBeenCalledTimes(1));
    expect(applyTopologyPatch.mock.calls[0]?.[1].patch.operations[0]).toEqual({
      op: "update_node",
      id: "cw_logs",
      changes: { pricing: { region: "us-east-1", quantity: 2 } }
    });
  });

  it("closes pricing notice, unknown SKUs, and unpriced nodes banners with × without reload", async () => {
    const reportWithWarnings: PricingReport = {
      ...BULK_REPORT,
      unknown_sku_node_ids: ["node_bad"],
      unpriced_node_ids: ["node_ext"]
    };
    const syncOfficialPricing = vi.fn().mockResolvedValue({
      publication_date: "2026-12-15",
      regions: ["us-east-1"],
      service_count: 1,
      sku_count: 1,
      content_hash: "sha256:ok",
      snapshot_path_redacted: "p",
      unchanged: true
    });
    const api = autoSyncApi({ getPricingReport: vi.fn().mockResolvedValue(reportWithWarnings), syncOfficialPricing });

    render(<PricingWorkbenchView api={api} docId="doc_p2" activePageId="page_main" document={DOC} />);
    await screen.findByTestId("pricing-unknown-skus");
    expect(screen.getByTestId("pricing-unpriced-nodes")).toBeTruthy();

    fireEvent.click(screen.getByTestId("pricing-sync-btn"));
    await screen.findByTestId("pricing-notice");

    const notice = screen.getByTestId("pricing-notice");
    fireEvent.click(within(notice).getByRole("button", { name: "Dismiss notification" }));
    expect(screen.queryByTestId("pricing-notice")).toBeNull();

    const unknownBox = screen.getByTestId("pricing-unknown-skus");
    fireEvent.click(within(unknownBox).getByRole("button", { name: "Dismiss notification" }));
    expect(screen.queryByTestId("pricing-unknown-skus")).toBeNull();

    const unpricedBox = screen.getByTestId("pricing-unpriced-nodes");
    fireEvent.click(within(unpricedBox).getByRole("button", { name: "Dismiss notification" }));
    expect(screen.queryByTestId("pricing-unpriced-nodes")).toBeNull();
  });

  it("blocks non-numeric keys and sanitizes paste/change on Pricing budget and quantity inputs", async () => {
    const getPricingReport = vi.fn().mockResolvedValue(BULK_REPORT);
    const api = autoSyncApi({ getPricingReport });

    render(<PricingWorkbenchView api={api} docId="doc_p2" activePageId="page_main" document={DOC} />);
    const budgetInput = (await screen.findByTestId("pricing-budget-input")) as HTMLInputElement;
    const qtyInput = (await screen.findByTestId("pricing-qty-ec2_1")) as HTMLInputElement;

    for (const el of [budgetInput, qtyInput]) {
      for (const key of ["-", "+", "e", "E", "a"]) {
        const evt = new KeyboardEvent("keydown", { key, bubbles: true, cancelable: true });
        el.dispatchEvent(evt);
        expect(evt.defaultPrevented).toBe(true);
      }
      const pasteEvt = new Event("paste", { bubbles: true, cancelable: true }) as any;
      pasteEvt.clipboardData = { getData: () => "abc" };
      el.dispatchEvent(pasteEvt);
      expect(pasteEvt.defaultPrevented).toBe(true);
    }

    fireEvent.change(budgetInput, { target: { value: "e500-abc.25.9" } });
    expect(budgetInput.value).toBe("500.259");
    fireEvent.change(qtyInput, { target: { value: "-12.3.4x" } });
    expect(qtyInput.value).toBe("12.34");
  });
});
