import React, { Suspense, lazy, useMemo } from "react";

import { EXPORT_FORMAT_REGISTRY } from "../../api/exportFormatRegistry";
import type { DocumentApiPort } from "../../api/client";
import type {
  ArchitectureDocument,
  ExportFormat,
  ExportThemePreset,
  LayoutResult,
  ThemePreset,
  VersionSummary,
  WorkbenchTab
} from "../../api/types";
import type { ConflictContext } from "../../hooks/ai/useConflictRecovery";
import type { McpProposalPreviewDto, McpProposalSummaryDto } from "../../api/types";
import type { VersionPreviewSlot } from "../../hooks/canvas/usePreviewCoordinator";
import type { IacImportPreviewState } from "../modals/IacImportPreviewModal";
import type { SelectedElement } from "../canvas/ArchitectureCanvas";
import type { PaletteAction } from "../canvas/overlays/QuickSearchModal";
import type { TourRevealTarget } from "../tour/tourSteps";
import { WORKBENCH_TAB_REGISTRY } from "../workbench/tabRegistry";

const QuickSearchModal = lazy(() => import("../canvas/overlays/QuickSearchModal"));
const McpApprovalInboxModal = lazy(() =>
  import("../ai/McpApprovalInboxModal").then((m) => ({ default: m.McpApprovalInboxModal }))
);
const ConflictResolutionModal = lazy(() =>
  import("../modals/ConflictResolutionModal").then((m) => ({ default: m.ConflictResolutionModal }))
);
const IacImportPreviewModal = lazy(() =>
  import("../modals/IacImportPreviewModal").then((m) => ({ default: m.IacImportPreviewModal }))
);
const ShortcutsModal = lazy(() =>
  import("../modals/ShortcutsModal").then((m) => ({ default: m.ShortcutsModal }))
);
const VersionHistoryModal = lazy(() =>
  import("../modals/VersionHistoryModal").then((m) => ({ default: m.VersionHistoryModal }))
);
const TourGuideOverlay = lazy(() => import("../tour/TourGuideOverlay"));

const S: React.FC<{ children: React.ReactNode }> = ({ children }) => <Suspense fallback={null}>{children}</Suspense>;

export interface OverlaysDocSlice {
  activeDocId: string;
  activeDoc: ArchitectureDocument | null;
  activePageId: string;
  layout: LayoutResult | null;
  revision: number;
  busy: boolean;
  triggerFit: () => void;
  handleExport: (
    format: ExportFormat,
    scale?: number,
    filenameExt?: string,
    themeOverride?: ExportThemePreset
  ) => void;
  handleSwitchPage: (pageId: string) => void;
}

export interface OverlaysIacImportSlice {
  preview: IacImportPreviewState | null;
  onSelectKind: (kind: string) => void;
  onApprove: () => void;
  onClose: () => void;
}

export interface OverlaysMcpInboxSlice {
  inboxOpen: boolean;
  setInboxOpen: (open: boolean) => void;
  proposals: McpProposalSummaryDto[];
  mcpPreview: McpProposalPreviewDto | null;
  highlightedProposalId: string | null;
  refreshProposals: () => Promise<void>;
  previewProposal: (id: string) => Promise<void>;
  approveProposal: (id: string) => Promise<void>;
  rejectProposal: (id: string) => Promise<void>;
}

export interface OverlaysHistorySlice {
  versionsOpen: boolean;
  setVersionsOpen: (open: boolean) => void;
  versions: VersionSummary[];
  handleRestoreVersion: (versionId: string) => Promise<void>;
}

export interface OverlaysConflictSlice {
  conflict: ConflictContext | null;
  resolving: boolean;
  reloadLatest: () => Promise<void>;
  reloadAndRerunAi: () => Promise<void>;
  clearConflict: () => void;
}

export interface OverlaysPreviewSlice {
  handlePreviewVersion: (slot: VersionPreviewSlot) => void;
  clearNonAiMcp: () => void;
}

export interface WorkspaceOverlaysProps {
  api: Pick<DocumentApiPort, "getVersionDiff">;
  doc: OverlaysDocSlice;
  iacImport: OverlaysIacImportSlice;
  mcpInbox: OverlaysMcpInboxSlice;
  history: OverlaysHistorySlice;
  conflictRecovery: OverlaysConflictSlice;
  previews: OverlaysPreviewSlice;
  quickSearchOpen: boolean;
  setQuickSearchOpen: (v: boolean) => void;
  shortcutsOpen: boolean;
  setShortcutsOpen: (v: boolean) => void;
  tourOpen?: boolean;
  setTourOpen?: (v: boolean) => void;
  onTourRevealChange?: (target: TourRevealTarget) => void;
  activeTab: WorkbenchTab;
  setActiveTab: (t: WorkbenchTab) => void;
  setSelected: (s: SelectedElement | null) => void;
  viewportFocusRef: React.MutableRefObject<((x: number, y: number) => void) | null>;
  onAutoLayout?: () => void;
  onThemeChange?: (theme: ThemePreset) => void;
}

export const WorkspaceOverlays: React.FC<WorkspaceOverlaysProps> = ({
  api,
  doc,
  iacImport,
  mcpInbox,
  history,
  conflictRecovery,
  previews,
  quickSearchOpen,
  setQuickSearchOpen,
  shortcutsOpen,
  setShortcutsOpen,
  tourOpen,
  setTourOpen,
  onTourRevealChange,
  activeTab,
  setActiveTab,
  setSelected,
  viewportFocusRef,
  onAutoLayout,
  onThemeChange
}) => {
  const paletteActions = useMemo<PaletteAction[]>(() => {
    const acts: PaletteAction[] = [
      { id: "action-fit-view", label: "Fit View", meta: "Action · Canvas viewport", run: () => { setActiveTab("canvas"); doc.triggerFit(); } },
      { id: "action-mcp-inbox", label: "Open MCP Inbox", meta: "Action · Pending proposals", run: () => mcpInbox.setInboxOpen(true) }
    ];
    if (setTourOpen) {
      acts.push({ id: "action-tour-guide", label: "Start Tour Guide", meta: "Action · Interactive walkthrough", run: () => { setActiveTab("canvas"); setTourOpen(true); } });
    }
    if (onAutoLayout && doc.activeDocId) {
      acts.push({ id: "action-auto-layout", label: "Auto-Layout", meta: "Action · Re-compute Rust geometry", run: () => { setActiveTab("canvas"); onAutoLayout(); } });
    }
    if (doc.activeDocId) {
      acts.push({
        id: "action-version-history",
        label: "Version History",
        meta: `Action · Snapshots & diffs (r${doc.revision})`,
        run: () => history.setVersionsOpen(true)
      });
      for (const fmt of EXPORT_FORMAT_REGISTRY) {
        if (fmt.downloadMode === "artifact" && "inCommandPalette" in fmt && fmt.inCommandPalette) {
          acts.push({
            id: `action-export-${fmt.id}`,
            label: `Export ${fmt.id.toUpperCase()}`,
            meta: "Action · Export diagram",
            run: () => void doc.handleExport(fmt.id)
          });
        }
      }
    }
    for (const tab of WORKBENCH_TAB_REGISTRY) {
      acts.push({ id: `action-tab-${tab.id}`, label: tab.paletteTitle, meta: "Action · Navigation", run: () => setActiveTab(tab.id) });
    }
    if (onThemeChange) {
      for (const t of ["system", "light", "dark"] as const) {
        acts.push({ id: `action-theme-${t}`, label: `Theme: ${t[0].toUpperCase()}${t.slice(1)}`, meta: "Action · Appearance", run: () => onThemeChange(t) });
      }
    }
    return acts;
  }, [doc.activeDocId, doc.revision, doc.triggerFit, doc.handleExport, history.setVersionsOpen, mcpInbox.setInboxOpen, setActiveTab, setTourOpen, onAutoLayout, onThemeChange]);

  return (
    <>
      {history.versionsOpen ? (
        <S>
          <VersionHistoryModal
            open={history.versionsOpen}
            versions={history.versions}
            currentRevision={doc.revision}
            busy={doc.busy}
            onClose={() => history.setVersionsOpen(false)}
            onInspectDiff={(vid) => api.getVersionDiff(doc.activeDocId, vid)}
            onPreviewVersion={(slot) => { history.setVersionsOpen(false); previews.handlePreviewVersion(slot); }}
            onRestore={(vid) => { history.setVersionsOpen(false); return history.handleRestoreVersion(vid); }}
          />
        </S>
      ) : null}

      {quickSearchOpen ? (
        <S>
          <QuickSearchModal
            open={quickSearchOpen}
            document={doc.activeDoc}
            activePageId={doc.activePageId}
            layout={doc.layout}
            actions={paletteActions}
            onClose={() => setQuickSearchOpen(false)}
            onSwitchPage={doc.handleSwitchPage}
            onSelectAndFocus={(sel, center) => {
              setSelected(sel);
              if (activeTab !== "canvas") setActiveTab("canvas");
              if (center) setTimeout(() => viewportFocusRef.current?.(center.x, center.y), 0);
            }}
          />
        </S>
      ) : null}

      {mcpInbox.inboxOpen ? (
        <S>
          <McpApprovalInboxModal
            open={mcpInbox.inboxOpen}
            docId={doc.activeDocId}
            currentRevision={doc.revision}
            proposals={mcpInbox.proposals}
            selectedPreview={mcpInbox.mcpPreview}
            highlightedProposalId={mcpInbox.highlightedProposalId}
            busy={doc.busy}
            onClose={() => mcpInbox.setInboxOpen(false)}
            onRefresh={() => void mcpInbox.refreshProposals()}
            onPreview={(pid) => void mcpInbox.previewProposal(pid)}
            onApprove={(pid) => void mcpInbox.approveProposal(pid)}
            onReject={(pid) => void mcpInbox.rejectProposal(pid)}
          />
        </S>
      ) : null}

      {iacImport.preview ? (
        <S>
          <IacImportPreviewModal
            state={iacImport.preview}
            busy={doc.busy}
            onSelectKind={iacImport.onSelectKind}
            onApprove={iacImport.onApprove}
            onClose={iacImport.onClose}
          />
        </S>
      ) : null}

      {conflictRecovery.conflict ? (
        <S>
          <ConflictResolutionModal
            conflict={conflictRecovery.conflict}
            busy={doc.busy || conflictRecovery.resolving}
            onReloadLatest={async () => {
              await conflictRecovery.reloadLatest();
              previews.clearNonAiMcp();
            }}
            onReloadAndRerunAi={async () => {
              previews.clearNonAiMcp();
              await conflictRecovery.reloadAndRerunAi();
            }}
            onDismiss={conflictRecovery.clearConflict}
          />
        </S>
      ) : null}

      {shortcutsOpen ? (
        <S>
          <ShortcutsModal open={shortcutsOpen} onClose={() => setShortcutsOpen(false)} />
        </S>
      ) : null}

      {tourOpen && setTourOpen ? (
        <S>
          <TourGuideOverlay
            open={tourOpen}
            onClose={() => {
              onTourRevealChange?.(null);
              setTourOpen(false);
            }}
            onRevealChange={onTourRevealChange}
          />
        </S>
      ) : null}
    </>
  );
};

export default WorkspaceOverlays;
