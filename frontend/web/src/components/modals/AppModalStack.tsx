import React, { Suspense, lazy } from "react";

import type { LocalCanvasApiPort } from "../../api/client";
import type { ArchitecturePage, ThemePreset, WorkbenchTab } from "../../api/types";
import type { SelectedElement } from "../canvas/ArchitectureCanvas";
import type { useDocumentActions } from "../../hooks/document/useDocumentActions";
import type { useMcpInbox } from "../../hooks/useMcpInbox";
import type { usePreviewCoordinator } from "../../hooks/canvas/usePreviewCoordinator";
import type { useSessionModels } from "../../hooks/ai/useSessionModels";
import type { useWorkbenchState } from "../../hooks/useWorkbenchState";
import type { useWorkspaceDocs } from "../../hooks/document/useWorkspaceDocs";
import type { TourRevealTarget } from "../tour/tourSteps";

const McpTokenModal = lazy(() => import("../toolbar/McpTokenModal"));
const AppUpdateModal = lazy(() => import("./update/AppUpdateModal"));
const AiModelsModal = lazy(() => import("../ai/models/AiModelsModal"));
const AwsImportModal = lazy(() => import("./AwsImportModal"));
const WorkspaceOverlays = lazy(() => import("../shell/WorkspaceOverlays"));
const ToastStack = lazy(() => import("../shell/ToastStack").then((m) => ({ default: m.ToastStack })));

const S: React.FC<{ children: React.ReactNode }> = ({ children }) => <Suspense fallback={null}>{children}</Suspense>;

export interface AppModalStackProps {
  api: LocalCanvasApiPort;
  mcpTokenOpen: boolean;
  setMcpTokenOpen: (v: boolean) => void;
  updateModalOpen: boolean;
  setUpdateModalOpen: (v: boolean) => void;
  updateStatus: import("../../api/services/systemUpdateApi").AppUpdateCheckDto | null;
  setUpdateStatus: (dto: import("../../api/services/systemUpdateApi").AppUpdateCheckDto | null) => void;
  aiModelsOpen: boolean;
  setAiModelsOpen: (v: boolean) => void;
  awsImportOpen: boolean;
  setAwsImportOpen: (v: boolean) => void;
  quickSearchOpen: boolean;
  setQuickSearchOpen: (v: boolean) => void;
  shortcutsOpen: boolean;
  setShortcutsOpen: (v: boolean) => void;
  setTourReveal: (t: TourRevealTarget) => void;
  viewportFocusRef: React.MutableRefObject<((x: number, y: number) => void) | null>;
  activeTab: WorkbenchTab;
  setActiveTab: (t: WorkbenchTab) => void;
  setSelected: (s: SelectedElement | null) => void;
  setTheme: (t: ThemePreset) => void;
  triggerFit: () => void;
  refreshAll: ReturnType<typeof useWorkspaceDocs>["refreshAll"];
  session: ReturnType<typeof useWorkspaceDocs>["session"];
  doc: ReturnType<typeof useWorkspaceDocs>["doc"];
  docHistory: ReturnType<typeof useWorkspaceDocs>["history"];
  docActions: ReturnType<typeof useDocumentActions>;
  models: ReturnType<typeof useSessionModels>;
  ai: ReturnType<typeof useWorkbenchState>["ai"];
  mcpInbox: ReturnType<typeof useMcpInbox>;
  history: ReturnType<typeof useWorkbenchState>["history"];
  conflictRecovery: ReturnType<typeof useWorkbenchState>["conflictRecovery"];
  previews: ReturnType<typeof usePreviewCoordinator>;
  handleAutoLayout: () => void;
  busy: boolean;
  pages: ArchitecturePage[];
  tourOpen: boolean;
  setTourOpen: (v: boolean) => void;
}

export const AppModalStack: React.FC<AppModalStackProps> = (p) => {
  const { doc, session, docActions, conflictRecovery, history, mcpInbox, activeTab, setActiveTab, setSelected, triggerFit } = p;
  const hasOverlay =
    history.versionsOpen ||
    p.quickSearchOpen ||
    mcpInbox.inboxOpen ||
    Boolean(docActions.iacImportPreview || conflictRecovery.conflict) ||
    p.shortcutsOpen ||
    p.tourOpen;

  return (
    <>
      {session.toasts.length > 0 ? (
        <S>
          <ToastStack toasts={session.toasts} onDismiss={session.dismissToast} onPause={session.pauseToast} onResume={session.resumeToast} />
        </S>
      ) : null}

      {p.mcpTokenOpen ? (
        <S>
          <McpTokenModal open={p.mcpTokenOpen} api={p.api} onClose={() => p.setMcpTokenOpen(false)} />
        </S>
      ) : null}

      {p.updateModalOpen ? (
        <S>
          <AppUpdateModal
            open={p.updateModalOpen}
            initialStatus={p.updateStatus}
            checkUpdate={(force) => p.api.checkAppUpdate(force)}
            applyUpdate={(opts) => p.api.applyAppUpdate(opts)}
            rollbackUpdate={(opts) => p.api.rollbackAppUpdate(opts)}
            probeServerReady={() => (p.api.isServerReady ? p.api.isServerReady() : Promise.resolve(true))}
            onReloadPage={() => window.location.reload()}
            onClose={() => p.setUpdateModalOpen(false)}
          />
        </S>
      ) : null}

      {p.aiModelsOpen ? (
        <S>
          <AiModelsModal
            open={p.aiModelsOpen}
            sessionModels={p.models.sessionModels}
            selectedModelKey={p.models.selectedModelKey}
            busy={p.ai.aiBusy || p.busy}
            onSelectModelKey={p.models.setSelectedModelKey}
            onSaveModel={p.models.handleSaveSessionModel}
            onDeleteModel={p.models.handleDeleteSessionModel}
            onTestModel={p.models.handleTestSessionModel}
            onClose={() => p.setAiModelsOpen(false)}
          />
        </S>
      ) : null}

      {p.awsImportOpen ? (
        <S>
          <AwsImportModal
            open={p.awsImportOpen}
            api={p.api}
            activeDocId={doc.activeDocId}
            onPreviewDiscovery={p.previews.handlePreviewDiscovery}
            onNotice={session.showInfo}
            onClose={() => p.setAwsImportOpen(false)}
          />
        </S>
      ) : null}

      {hasOverlay ? (
        <S>
          <WorkspaceOverlays
            api={p.api}
            doc={{
              activeDocId: doc.activeDocId,
              activeDoc: doc.activeDoc,
              activePageId: doc.activePageId,
              layout: doc.layout,
              revision: doc.revision,
              busy: p.busy,
              triggerFit,
              handleExport: docActions.handleExport,
              handleSwitchPage: doc.handleSwitchPage
            }}
            iacImport={{
              preview: docActions.iacImportPreview,
              onSelectKind: (k) => void docActions.handleSelectIacImportKind(k),
              onApprove: () => void docActions.handleApproveIacImport(),
              onClose: docActions.closeIacImportPreview
            }}
            mcpInbox={mcpInbox}
            history={{
              versionsOpen: history.versionsOpen,
              setVersionsOpen: history.setVersionsOpen,
              versions: p.docHistory.versions,
              handleRestoreVersion: history.handleRestoreVersion
            }}
            conflictRecovery={conflictRecovery}
            previews={p.previews}
            quickSearchOpen={p.quickSearchOpen}
            setQuickSearchOpen={p.setQuickSearchOpen}
            shortcutsOpen={p.shortcutsOpen}
            setShortcutsOpen={p.setShortcutsOpen}
            tourOpen={p.tourOpen}
            setTourOpen={p.setTourOpen}
            onTourRevealChange={p.setTourReveal}
            activeTab={activeTab}
            setActiveTab={setActiveTab}
            setSelected={setSelected}
            viewportFocusRef={p.viewportFocusRef}
            onAutoLayout={p.handleAutoLayout}
            onThemeChange={p.setTheme}
          />
        </S>
      ) : null}
    </>
  );
};

export default AppModalStack;
