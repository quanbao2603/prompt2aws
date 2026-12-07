import React from "react";

import type { LocalCanvasApiPort } from "../api/client";
import type { WorkbenchTab } from "../api/types";
import type { useConflictRecovery } from "../hooks/useConflictRecovery";
import type { useMcpInbox } from "../hooks/useMcpInbox";
import type { usePreviewCoordinator } from "../hooks/usePreviewCoordinator";
import type { useVersionHistory } from "../hooks/useVersionHistory";
import type { useWorkspaceDocs } from "../hooks/useWorkspaceDocs";
import type { SelectedElement } from "./canvas/ArchitectureCanvas";
import QuickSearchModal from "./canvas/QuickSearchModal";
import { McpApprovalInboxModal } from "./ai/McpApprovalInboxModal";
import { ConflictResolutionModal } from "./ConflictResolutionModal";
import { IacImportPreviewModal } from "./IacImportPreviewModal";
import { ShortcutsModal } from "./ShortcutsModal";
import { ToastStack } from "./ToastStack";
import { VersionHistoryModal } from "./VersionHistoryModal";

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
  viewportFocusRef
}) => (
  <>
    {history.versionsOpen ? (
      <VersionHistoryModal
        open={history.versionsOpen}
        versions={ws.versions}
        currentRevision={ws.revision}
        busy={ws.busy}
        onClose={() => history.setVersionsOpen(false)}
        onInspectDiff={(vid) => api.getVersionDiff(ws.activeDocId, vid)}
        onPreviewVersion={(slot) => { history.setVersionsOpen(false); previews.handlePreviewVersion(slot); }}
        onRestore={(vid) => { history.setVersionsOpen(false); return history.handleRestoreVersion(vid, false); }}
      />
    ) : null}

    {quickSearchOpen ? (
      <QuickSearchModal
        open={quickSearchOpen}
        document={ws.activeDoc}
        activePageId={ws.activePageId}
        layout={ws.layout}
        onClose={() => setQuickSearchOpen(false)}
        onSelectAndFocus={(sel, center) => {
          setSelected(sel);
          if (activeTab !== "canvas") setActiveTab("canvas");
          if (center) setTimeout(() => viewportFocusRef.current?.(center.x, center.y), 0);
        }}
      />
    ) : null}

    {mcpInbox.inboxOpen ? (
      <McpApprovalInboxModal
        open={mcpInbox.inboxOpen}
        docId={ws.activeDocId}
        currentRevision={ws.revision}
        proposals={mcpInbox.proposals}
        selectedPreview={mcpInbox.mcpPreview}
        busy={ws.busy}
        onClose={() => mcpInbox.setInboxOpen(false)}
        onRefresh={() => void mcpInbox.refreshProposals()}
        onPreview={(pid) => void mcpInbox.previewProposal(pid)}
        onApprove={(pid) => void mcpInbox.approveProposal(pid)}
        onReject={(pid) => void mcpInbox.rejectProposal(pid)}
      />
    ) : null}

    {ws.iacImportPreview ? (
      <IacImportPreviewModal
        state={ws.iacImportPreview}
        busy={ws.busy}
        onSelectKind={(k) => void ws.handleSelectIacImportKind(k)}
        onApprove={() => void ws.handleApproveIacImport()}
        onClose={ws.closeIacImportPreview}
      />
    ) : null}

    {conflictRecovery.conflict ? (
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
    ) : null}

    {shortcutsOpen ? (
      <ShortcutsModal open={shortcutsOpen} onClose={() => setShortcutsOpen(false)} />
    ) : null}

    {ws.toasts.length > 0 ? (
      <ToastStack
        toasts={ws.toasts}
        onDismiss={ws.dismissToast}
        onPause={ws.pauseToast}
        onResume={ws.resumeToast}
      />
    ) : null}
  </>
);

export default WorkspaceOverlays;
