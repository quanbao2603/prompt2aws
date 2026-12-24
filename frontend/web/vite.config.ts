import { defineConfig } from "vitest/config";
import react from "@vitejs/plugin-react";
import tailwindcss from "@tailwindcss/vite";

export default defineConfig({
  plugins: [react(), tailwindcss()],
  esbuild: { legalComments: "none" },
  build: {
    target: "es2022",
    modulePreload: false,
    manifest: true,
    rollupOptions: {
      treeshake: {
        propertyReadSideEffects: false,
        tryCatchDeoptimization: false,
        unknownGlobalSideEffects: false
      },
      output: {
        compact: true,
        hoistTransitiveImports: false,
        generatedCode: {
          preset: "es2015",
          symbols: false,
          arrowFunctions: true,
          constBindings: true,
          objectShorthand: true
        },
        manualChunks(id) {
          const norm = id.replace(/\\/g, "/");
          if (norm.includes("@xyflow/react")) return "react-flow";
          if (
            norm.includes("node_modules/react/") ||
            norm.includes("node_modules/react-dom/") ||
            norm.includes("node_modules/scheduler/")
          ) {
            return "react-vendor";
          }
          if (
            norm.includes("AwsServiceNode") ||
            norm.includes("AwsContainerNode") ||
            norm.includes("AwsAnnotationNode") ||
            norm.includes("OrthogonalRustEdge") ||
            norm.includes("CanvasNodes") ||
            norm.includes("CanvasViewport") ||
            norm.includes("useViewportControls") ||
            norm.includes("canvasContext")
          ) {
            return "canvas-nodes";
          }
          if (
            norm.includes("SampleDropdown") ||
            norm.includes("AwsImportModal") ||
            norm.includes("IacImportPreviewModal") ||
            norm.includes("importClassifier") ||
            norm.includes("iacImportWorkflow") ||
            norm.includes("AiModelsModal") ||
            norm.includes("AiModelsSidebar") ||
            norm.includes("AddModelForm") ||
            norm.includes("ModelCard") ||
            norm.includes("ProviderPresetPicker")
          ) {
            return "modal-import";
          }
          if (
            norm.includes("ArchitectureSpecModal") ||
            norm.includes("CanvasFeatureOverlays") ||
            norm.includes("MermaidImportModal") ||
            norm.includes("AppModalStack") ||
            norm.includes("systemUpdateApi") ||
            norm.includes("/src/components/modals/update/")
          ) {
            return "spec-modal";
          }
          if (
            norm.includes("CanvasPlaybackBar") ||
            norm.includes("AlignmentGuidesOverlay") ||
            norm.includes("useCanvasPlayback") ||
            norm.includes("previewCoordinatorActions") ||
            norm.includes("WorkspaceBanners") ||
            norm.includes("ToastStack") ||
            norm.includes("DismissibleBanner") ||
            norm.includes("/src/components/tour/")
          ) {
            return "canvas-playback";
          }
          if (norm.includes("/src/components/ministack/")) {
            return "ministack-sandbox";
          }
          if (norm.includes("/src/components/code/")) {
            return "code-highlight";
          }
          if (
            norm.includes("CatalogSidebar") ||
            norm.includes("LeftPanelDrawer") ||
            norm.includes("OutlinePanel") ||
            norm.includes("PageTabsBar") ||
            norm.includes("SelectionAlignBar") ||
            norm.includes("QuickConnectPicker") ||
            norm.includes("DocumentDropdown") ||
            norm.includes("ExportDropdown") ||
            norm.includes("McpTokenModal") ||
            norm.includes("CanvasMiniMap") ||
            norm.includes("CanvasDockPanelMenu") ||
            norm.includes("CanvasDockSettingsMenu")
          ) {
            return "canvas-panels";
          }
          if (
            norm.includes("PropertiesPanel") ||
            norm.includes("EdgePropertiesForm") ||
            norm.includes("AnnotationPropertiesForm") ||
            norm.includes("NodePostureSection") ||
            norm.includes("postureRegistry") ||
            norm.includes("ModalShell") ||
            norm.includes("WorkspaceOverlays") ||
            norm.includes("ConflictResolutionModal") ||
            norm.includes("ShortcutsModal") ||
            norm.includes("CanvasPreviewBanner") ||
            norm.includes("InlineRenameInput") ||
            norm.includes("autofixPreview") ||
            norm.includes("QuickSearchModal") ||
            norm.includes("LaserPointerOverlay")
          ) {
            return "inspector-panel";
          }
          if (
            norm.includes("clipboardAlign") ||
            norm.includes("alignDistribute") ||
            norm.includes("clipboardSnapshot") ||
            norm.includes("canvasMutationActions") ||
            norm.includes("canvasBatchActions") ||
            norm.includes("annotationActions") ||
            norm.includes("aiArchitectActions") ||
            norm.includes("mcpInboxActions") ||
            norm.includes("documentMutationActions") ||
            norm.includes("topologyPatchBuilder") ||
            norm.includes("pinPatchBuilder") ||
            norm.includes("edgeWaypointBuilder") ||
            norm.includes("documentWriteApi") ||
            norm.includes("exportFormatRegistry") ||
            norm.includes("aiApi") ||
            norm.includes("artifactDownload") ||
            norm.includes("ToolsDropdown")
          ) {
            return "lazy-mutations";
          }
          if (
            norm.includes("/src/components/governance/Drift") ||
            norm.includes("/src/components/governance/drift")
          ) {
            return "workbench-drift";
          }
          if (
            norm.includes("governanceApi") ||
            norm.includes("/src/components/governance/") ||
            norm.includes("McpApprovalInboxModal")
          ) {
            return "workbench-governance";
          }
          if (
            norm.includes("/src/components/workbench/terraform/")
          ) {
            return "workbench-terraform";
          }
          if (norm.includes("/src/components/workbench/discovery/")) {
            return "workbench-discovery";
          }
          if (norm.includes("/src/components/workbench/simulation/")) {
            return "workbench-simulation";
          }
          if (
            norm.includes("workbenchApi") ||
            norm.includes("WorkbenchRouter") ||
            norm.includes("/src/components/workbench/") ||
            norm.includes("VersionHistoryModal")
          ) {
            return "workbench-views";
          }
          if (
            norm.includes("/src/assets/logo.svg") ||
            norm.endsWith("/src/hooks/useAwsIcon.ts") ||
            norm.endsWith("/src/hooks/useOutsideClick.ts") ||
            norm.endsWith("/src/hooks/useMcpInbox.ts") ||
            norm.endsWith("/src/components/SvgIcon.tsx") ||
            norm.includes("viewportInteraction") ||
            norm.includes("/src/canvas/viewModel") ||
            norm.includes("/src/canvas/rustEdgePath") ||
            norm.includes("/src/canvas/containerPresentation") ||
            norm.includes("/src/canvas/edgeHandles") ||
            norm.includes("/src/api/")
          ) {
            return "canvas-adapter";
          }
          if (
            norm.includes("/src/components/ai/") ||
            norm.includes("SpecEditorModal") ||
            norm.includes("SpecCoverageSummary") ||
            norm.includes("specTemplates")
          ) {
            return "ai-drawer";
          }
          if (
            norm.includes("/src/collab/") ||
            norm.includes("/src/components/collab/") ||
            norm.includes("useCollabSession")
          ) {
            return "collab-p2p";
          }
          return undefined;
        }
      }
    }
  },
  server: {
    host: "127.0.0.1",
    port: 5173,
    proxy: {
      "/api": "http://127.0.0.1:47831"
    }
  },
  test: {
    environment: "jsdom",
    globals: false,
    exclude: ["node_modules/**", "dist/**", "e2e/**"]
  }
});
