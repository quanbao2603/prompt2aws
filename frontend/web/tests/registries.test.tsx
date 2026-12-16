import React from "react";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import { resolveArtifactExtension, execExportArtifact, execExportBundle } from "../src/api/artifactDownload";
import { createDocumentWriteApi } from "../src/api/documentWriteApi";
import {
  DEFAULT_BUNDLE_FORMAT,
  EXPORT_FORMAT_REGISTRY,
  getExportFormatEntry
} from "../src/api/exportFormatRegistry";
import { ExportDropdown } from "../src/components/toolbar/ExportDropdown";
import { ToolsDropdown } from "../src/components/toolbar/ToolsDropdown";
import { TopToolbar } from "../src/components/toolbar/TopToolbar";
import { WorkbenchRouter } from "../src/components/WorkbenchRouter";
import {
  WORKBENCH_TAB_REGISTRY,
  getWorkbenchTabEntry,
  getWorkbenchToolTabs,
  type WorkbenchTab
} from "../src/components/workbench/tabRegistry";
import { WorkspaceOverlays } from "../src/components/WorkspaceOverlays";
import type { LocalCanvasApiPort } from "../src/api/client";
import type { OverlaysConflictSlice, OverlaysHistorySlice, OverlaysMcpInboxSlice, OverlaysPreviewSlice } from "../src/components/WorkspaceOverlays";

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

describe("WORKBENCH_TAB_REGISTRY (S3-6)", () => {
  it("contains unique, complete metadata for canvas and every tool tab", () => {
    const ids = WORKBENCH_TAB_REGISTRY.map((entry) => entry.id);
    expect(new Set(ids).size).toBe(ids.length);
    expect(ids).toEqual([
      "canvas",
      "findings",
      "drift",
      "terraform",
      "pricing",
      "simulation",
      "discovery"
    ]);

    for (const entry of WORKBENCH_TAB_REGISTRY) {
      expect(entry.label.trim().length).toBeGreaterThan(0);
      expect(entry.description.trim().length).toBeGreaterThan(0);
      expect(entry.shortcutLabel.trim().length).toBeGreaterThan(0);
      expect(entry.paletteTitle).toBe(`Switch Tab: ${entry.label}`);
      expect(typeof entry.icon).toBe("function");
      expect(getWorkbenchTabEntry(entry.id)).toBe(entry);
    }

    const canvasEntry = getWorkbenchTabEntry("canvas");
    expect(canvasEntry?.inToolsDropdown).toBe(false);
    expect(canvasEntry?.lazyComponent).toBeNull();
    expect(canvasEntry?.renderView).toBeNull();

    const toolTabs = getWorkbenchToolTabs();
    expect(toolTabs).toHaveLength(ids.length - 1);
    const lazyRefs = new Set<unknown>();
    for (const tool of toolTabs) {
      expect(tool.id).not.toBe("canvas");
      expect(tool.inToolsDropdown).toBe(true);
      expect(tool.lazyComponent).not.toBeNull();
      expect(typeof tool.renderView).toBe("function");
      lazyRefs.add(tool.lazyComponent);
    }
    expect(lazyRefs.size).toBe(toolTabs.length);
  });

  it("drives ToolsDropdown and TopToolbar active label from WORKBENCH_TAB_REGISTRY", async () => {
    const onTabChange = vi.fn();
    const onClose = vi.fn();
    const { rerender } = render(
      <ToolsDropdown activeTab="canvas" onClose={onClose} onTabChange={onTabChange} />
    );

    const toolTabs = getWorkbenchToolTabs();
    const menuItems = screen.getAllByRole("menuitem");
    expect(menuItems).toHaveLength(toolTabs.length);

    for (const tab of toolTabs) {
      const btn = screen.getByRole("menuitem", { name: new RegExp(`^${tab.label}`, "i") });
      expect(btn.textContent).toContain(tab.description);
      fireEvent.click(btn);
      expect(onTabChange).toHaveBeenLastCalledWith(tab.id);
    }
    expect(onClose).toHaveBeenCalledTimes(toolTabs.length);

    const noop = vi.fn();
    rerender(
      <TopToolbar
        docState={{ documents: [], activeDocId: "", revision: 0 }}
        status={{ networkState: "local-only", catalogMode: "embedded", busy: false }}
        uiState={{ theme: "system", activeTab: "findings", canUndo: false, canRedo: false }}
        docActions={{ onSelectDocument: noop, onCreateSample: noop, onTriggerImport: noop }}
        exportActions={{ onExport: noop }}
        navActions={{
          onUndo: noop,
          onRedo: noop,
          onThemeChange: noop,
          onTabChange,
          onOpenAiGenerate: noop,
          onOpenVersions: noop,
          onToggleAiDrawer: noop
        }}
      />
    );

    const trigger = screen.getByTestId("workbench-tools-trigger");
    await waitFor(() => expect(trigger.textContent).toContain("Findings"));
  });

  it("drives WorkspaceOverlays command palette tab and export actions from registries", async () => {
    const setActiveTab = vi.fn<(t: WorkbenchTab) => void>();
    const handleExport = vi.fn().mockResolvedValue(undefined);
    const noop = vi.fn();

    render(
      <WorkspaceOverlays
        api={{} as LocalCanvasApiPort}
        doc={{
          activeDocId: "doc_reg",
          activeDoc: null,
          activePageId: "page_1",
          layout: null,
          revision: 1,
          busy: false,
          triggerFit: noop,
          handleExport,
          handleSwitchPage: noop
        }}
        iacImport={{
          preview: null,
          onSelectKind: noop,
          onApprove: noop,
          onClose: noop
        }}
        mcpInbox={
          {
            inboxOpen: false,
            setInboxOpen: noop,
            proposals: [],
            mcpPreview: null,
            highlightedProposalId: null,
            refreshProposals: noop,
            previewProposal: noop,
            approveProposal: noop,
            rejectProposal: noop
          } as unknown as OverlaysMcpInboxSlice
        }
        history={
          {
            versionsOpen: false,
            setVersionsOpen: noop,
            versions: [],
            handleRestoreVersion: noop
          } as unknown as OverlaysHistorySlice
        }
        conflictRecovery={
          {
            conflict: null,
            resolving: false,
            reloadLatest: noop,
            reloadAndRerunAi: noop,
            clearConflict: noop
          } as unknown as OverlaysConflictSlice
        }
        previews={
          {
            handlePreviewVersion: noop,
            clearNonAiMcp: noop
          } as unknown as OverlaysPreviewSlice
        }
        quickSearchOpen={true}
        setQuickSearchOpen={noop}
        shortcutsOpen={false}
        setShortcutsOpen={noop}
        activeTab="canvas"
        setActiveTab={setActiveTab}
        setSelected={noop}
        viewportFocusRef={{ current: null }}
      />
    );

    const searchInput = await screen.findByTestId("quick-search-input");
    fireEvent.change(searchInput, { target: { value: "> Switch Tab:" } });
    for (const tab of WORKBENCH_TAB_REGISTRY) {
      const btn = screen.getByTestId(`quick-search-item-action-tab-${tab.id}`);
      expect(btn.textContent).toContain(tab.paletteTitle);
    }

    fireEvent.change(searchInput, { target: { value: "> Export" } });
    const paletteExportFormats = EXPORT_FORMAT_REGISTRY.filter(
      (f) => f.downloadMode === "artifact" && "inCommandPalette" in f && f.inCommandPalette
    );
    expect(paletteExportFormats.map((f) => f.id)).toEqual(["svg", "png", "drawio"]);
    for (const fmt of paletteExportFormats) {
      const btn = screen.getByTestId(`quick-search-item-action-export-${fmt.id}`);
      expect(btn.textContent).toContain(`Export ${fmt.id.toUpperCase()}`);
    }
  });

  it("renders every registered non-canvas tab through WorkbenchRouter", async () => {
    const api = {
      getDiscoveryTargets: vi.fn().mockResolvedValue({
        targets: [],
        aws_profiles: []
      })
    } as unknown as React.ComponentProps<typeof WorkbenchRouter>["api"];

    const noop = vi.fn();
    const { rerender } = render(
      <WorkbenchRouter
        api={api}
        activeTab="findings"
        activeDocId=""
        bottleneckNodeIds={new Set()}
        onHighlightNodes={noop}
        onJumpToCanvas={noop}
        onApproveDiscoveredDoc={vi.fn()}
      />
    );

    expect(await screen.findByText(/AWS Well-Architected & Guardrails/i)).toBeTruthy();

    const expectedSnippets: Record<Exclude<WorkbenchTab, "canvas">, RegExp> = {
      findings: /AWS Well-Architected & Guardrails/i,
      drift: /Drift Detection & Controlled Bi-Directional Sync/i,
      terraform: /Terraform HCL Baseline/i,
      pricing: /Offline AWS Cost Estimator/i,
      simulation: /Bounded Discrete-Event Simulation/i,
      discovery: /Run Discovery Preview/i
    };

    for (const tab of getWorkbenchToolTabs()) {
      rerender(
        <WorkbenchRouter
          api={api}
          activeTab={tab.id}
          activeDocId=""
          bottleneckNodeIds={new Set()}
          onHighlightNodes={noop}
          onJumpToCanvas={noop}
          onApproveDiscoveredDoc={vi.fn()}
        />
      );
      expect(await screen.findByText(expectedSnippets[tab.id])).toBeTruthy();
    }
  });
});

describe("EXPORT_FORMAT_REGISTRY (S3-6)", () => {
  it("defines unique, valid metadata for all artifact and bundle formats", () => {
    const ids = EXPORT_FORMAT_REGISTRY.map((entry) => entry.id);
    expect(new Set(ids).size).toBe(ids.length);
    expect(ids).toEqual([
      "svg",
      "png",
      "drawio",
      "mermaid",
      "yaml",
      "json",
      "drawio_multipage",
      "svg_zip",
      "png_zip"
    ]);
    expect(DEFAULT_BUNDLE_FORMAT).toBe("svg_zip");

    const variantLabels: string[] = [];
    for (const entry of EXPORT_FORMAT_REGISTRY) {
      expect(entry.id).toBe(entry.id.toLowerCase());
      expect(entry.label.trim().length).toBeGreaterThan(0);
      expect(entry.ext.trim().length).toBeGreaterThan(0);
      expect(entry.mimeType.trim().length).toBeGreaterThan(0);
      expect(entry.menuVariants.length).toBeGreaterThan(0);
      expect(getExportFormatEntry(entry.id.toUpperCase())).toBe(entry);
      expect(resolveArtifactExtension(entry.id)).toBe(entry.ext);

      if (entry.downloadMode === "artifact") {
        expect(entry.endpoint).toBe("/export");
      } else {
        expect(entry.endpoint).toBe("/export-bundle");
        expect(entry.isBinary).toBe(true);
        expect(entry.ext).toBe("zip");
        expect(entry.supportsTheme).toBe(true);
        expect(entry.bundleFilenameSuffix?.endsWith(".zip")).toBe(true);
      }

      if ("supportsCopy" in entry && entry.supportsCopy) {
        expect(entry.copyLabel.trim().length).toBeGreaterThan(0);
        expect(entry.copyScale).toBeGreaterThan(0);
      }

      for (const variant of entry.menuVariants) {
        variantLabels.push(variant.label);
      }
    }
    expect(new Set(variantLabels).size).toBe(variantLabels.length);
  });

  it("routes documentWriteApi and artifactDownload identically via EXPORT_FORMAT_REGISTRY", async () => {
    const requestJson = vi.fn().mockResolvedValue({
      api_version: "v1",
      format: "mermaid",
      mime_type: "text/plain;charset=utf-8",
      fidelity: "lossy",
      warnings: [],
      content: { encoding: "utf-8", data: "flowchart LR" }
    });
    const requestArrayBuffer = vi.fn().mockResolvedValue(new Uint8Array([0x50, 0x4b]).buffer);
    const writeApi = createDocumentWriteApi(
      { requestJson },
      { requestArrayBuffer }
    );

    vi.stubGlobal("URL", { createObjectURL: vi.fn().mockReturnValue("blob:mock"), revokeObjectURL: vi.fn() });
    vi.spyOn(HTMLAnchorElement.prototype, "click").mockImplementation(() => undefined);
    const appendSpy = vi.spyOn(document.body, "appendChild");

    await execExportArtifact(writeApi, "doc_test", "mermaid", "dark", 1, undefined, undefined, "minimal_bw");
    expect(requestJson).toHaveBeenCalledWith(
      "/api/v1/documents/doc_test/export",
      expect.objectContaining({
        method: "POST",
        body: JSON.stringify({
          format: "mermaid",
          theme: "aws_official",
          scale: 1,
          strict_aws: false
        })
      })
    );
    expect((appendSpy.mock.calls[0]?.[0] as HTMLAnchorElement).download).toBe("doc_test.mmd");

    const bundleBlob = await writeApi.exportBundle("doc_test", {
      format: "png_zip",
      theme: "dark",
      scale: 2
    });
    expect(bundleBlob.type).toBe("application/zip");
    expect(requestArrayBuffer).toHaveBeenCalledWith(
      "/api/v1/documents/doc_test/export-bundle",
      expect.objectContaining({
        method: "POST",
        body: JSON.stringify({
          format: "png_zip",
          theme: "dark",
          scale: 2,
          strict_aws: false
        })
      })
    );

    await execExportBundle(writeApi, "doc_test", "png_zip", "light", 2, "dark");
    expect((appendSpy.mock.calls[1]?.[0] as HTMLAnchorElement).download).toBe("doc_test-png-bundle.zip");
  });

  it("renders all ExportDropdown variants and copy actions from EXPORT_FORMAT_REGISTRY", () => {
    const onExport = vi.fn();
    const onExportBundle = vi.fn();
    const onCopyExport = vi.fn();
    render(
      <ExportDropdown
        pageCount={2}
        onClose={vi.fn()}
        onExport={onExport}
        onExportBundle={onExportBundle}
        onCopyExport={onCopyExport}
      />
    );

    for (const entry of EXPORT_FORMAT_REGISTRY) {
      for (const variant of entry.menuVariants) {
        expect(screen.getByRole("button", { name: variant.label })).toBeTruthy();
      }
      if ("supportsCopy" in entry && entry.supportsCopy) {
        const copyBtn = screen.getByTestId(`export-copy-${entry.id}`);
        expect(copyBtn.textContent).toBe(entry.copyLabel);
        fireEvent.click(copyBtn);
        expect(onCopyExport).toHaveBeenLastCalledWith(entry.id, undefined);
      }
    }
  });
});
