import React, { Suspense, lazy, useMemo } from "react";

import type { LocalCanvasApiPort } from "../api/client";
import type { ThemePreset, WorkbenchTab } from "../api/types";
import type { useConflictRecovery } from "../hooks/useConflictRecovery";
import type { useMcpInbox } from "../hooks/useMcpInbox";
import type { usePreviewCoordinator } from "../hooks/usePreviewCoordinator";
import type { useVersionHistory } from "../hooks/useVersionHistory";
import type { useWorkspaceDocs } from "../hooks/useWorkspaceDocs";
import type { SelectedElement } from "./canvas/ArchitectureCanvas";
import type { PaletteAction } from "./canvas/QuickSearchModal";

const QuickSearchModal = lazy(() => import("./canvas/QuickSearchModal"));
const McpApprovalInboxModal = lazy(() =>
  import("./ai/McpApprovalInboxModal").then((m) => ({ default: m.McpApprovalInboxModal }))
);
const ConflictResolutionModal = lazy(() =>
  import("./ConflictResolutionModal").then((m) => ({ default: m.ConflictResolutionModal }))
);
const IacImportPreviewModal = lazy(() =>
  import("./IacImportPreviewModal").then((m) => ({ default: m.IacImportPreviewModal }))
);
const ShortcutsModal = lazy(() =>
  import("./ShortcutsModal").then((m) => ({ default: m.ShortcutsModal }))
);
const VersionHistoryModal = lazy(() =>
  import("./VersionHistoryModal").then((m) => ({ default: m.VersionHistoryModal }))
);

const S: React.FC<{ children: React.ReactNode }> = ({ children }) => <Suspense fallback={null}>{children}</Suspense>;

export interface WorkspaceOverlaysProps {
  api: LocalCanvasApiPort;
  ws: ReturnType<typeof useWorkspaceDocs>;
  mcpInbox: ReturnType<typeof useMcpInbox>;
  history: ReturnType<typeof useVersionHistory>;
  conflictRecovery: ReturnType<typeof useConflictRecovery>;
  previews: ReturnType<typeof usePreviewCoordinator>;
  quickSearchOpen: boolean;
  setQuickSearchOpen: (v: boolean) => void;
  shortcutsOpen: boolean;
  setShortcutsOpen: (v: boolean) => void;
  activeTab: WorkbenchTab;
  setActiveTab: (t: WorkbenchTab) => void;
  setSelected: (s: SelectedElement | null) => void;
  viewportFocusRef: React.MutableRefObject<((x: number, y: number) => void) | null>;
  onAutoLayout?: () => void;
  onThemeChange?: (theme: ThemePreset) => void;
}

export const WorkspaceOverlays: React.FC<WorkspaceOverlaysProps> = ({
  api,
  ws,
  mcpInbox,
  history,
  conflictRecovery,
  previews,
  quickSearchOpen,
  setQuickSearchOpen,
  shortcutsOpen,
  setShortcutsOpen,
  activeTab,
  setActiveTab,
  setSelected,
  viewportFocusRef,
  onAutoLayout,
  onThemeChange
}) => {
  const paletteActions = useMemo<PaletteAction[]>(() => {
    const acts: PaletteAction[] = [
      { id: "action-fit-view", label: "Fit View", meta: "Action · Canvas viewport", run: () => { setActiveTab("canvas"); ws.triggerFit(); } },
      { id: "action-mcp-inbox", label: "Open MCP Inbox", meta: "Action · Pending proposals", run: () => mcpInbox.setInboxOpen(true) }
    ];
    if (onAutoLayout && ws.activeDocId) {
      acts.push({ id: "action-auto-layout", label: "Auto-Layout", meta: "Action · Re-compute Rust geometry", run: () => { setActiveTab("canvas"); onAutoLayout(); } });
    }
    if (ws.activeDocId) {
      for (const fmt of ["svg", "png", "drawio"] as const) {
        acts.push({ id: `action-export-${fmt}`, label: `Export ${fmt.toUpperCase()}`, meta: "Action · Export diagram", run: () => void ws.handleExport(fmt) });
      }
    }
    for (const [id, lbl] of [["canvas", "Canvas"], ["findings", "Findings"], ["terraform", "Terraform"], ["pricing", "Pricing"], ["drift", "Drift"], ["simulation", "Simulation"], ["discovery", "Discovery"]] as const) {
      acts.push({ id: `action-tab-${id}`, label: `Switch Tab: ${lbl}`, meta: "Action · Navigation", run: () => setActiveTab(id) });
    }
    if (onThemeChange) {
      for (const t of ["system", "light", "dark"] as const) {
        acts.push({ id: `action-theme-${t}`, label: `Theme: ${t[0].toUpperCase()}${t.slice(1)}`, meta: "Action · Appearance", run: () => onThemeChange(t) });
      }
    }
    return acts;
  }, [ws, mcpInbox, setActiveTab, onAutoLayout, onThemeChange]);

  return (
    <>
      {history.versionsOpen ? (
        <S>
          <VersionHistoryModal
            open={history.versionsOpen}
            versions={ws.versions}
            currentRevision={ws.revision}
            busy={ws.busy}
            onClose={() => history.setVersionsOpen(false)}
            onInspectDiff={(vid) => api.getVersionDiff(ws.activeDocId, vid)}
            onPreviewVersion={(slot) => { history.setVersionsOpen(false); previews.handlePreviewVersion(slot); }}
            onRestore={(vid) => { history.setVersionsOpen(false); return history.handleRestoreVersion(vid); }}
          />
        </S>
      ) : null}

      {quickSearchOpen ? (
        <S>
          <QuickSearchModal
            open={quickSearchOpen}
            document={ws.activeDoc}
            activePageId={ws.activePageId}
            layout={ws.layout}
            actions={paletteActions}
            onClose={() => setQuickSearchOpen(false)}
            onSwitchPage={ws.handleSwitchPage}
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
            docId={ws.activeDocId}
            currentRevision={ws.revision}
            proposals={mcpInbox.proposals}
            selectedPreview={mcpInbox.mcpPreview}
            highlightedProposalId={mcpInbox.highlightedProposalId}
            busy={ws.busy}
            onClose={() => mcpInbox.setInboxOpen(false)}
            onRefresh={() => void mcpInbox.refreshProposals()}
            onPreview={(pid) => void mcpInbox.previewProposal(pid)}
            onApprove={(pid) => void mcpInbox.approveProposal(pid)}
            onReject={(pid) => void mcpInbox.rejectProposal(pid)}
          />
        </S>
      ) : null}

      {ws.iacImportPreview ? (
        <S>
          <IacImportPreviewModal
            state={ws.iacImportPreview}
            busy={ws.busy}
            onSelectKind={(k) => void ws.handleSelectIacImportKind(k)}
            onApprove={() => void ws.handleApproveIacImport()}
            onClose={ws.closeIacImportPreview}
          />
        </S>
      ) : null}

      {conflictRecovery.conflict ? (
        <S>
          <ConflictResolutionModal
            conflict={conflictRecovery.conflict}
            busy={ws.busy || conflictRecovery.resolving}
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
    </>
  );
};

export default WorkspaceOverlays;
