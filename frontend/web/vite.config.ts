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
            norm.includes("canvasContext") ||
            norm.includes("WelcomeEmptyState") ||
            norm.includes("SampleDropdown")
          ) {
            return "canvas-nodes";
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
            norm.includes("SettingsDropdown") ||
            norm.includes("McpTokenModal") ||
            norm.includes("AnnotationAddMenu")
          ) {
            return "canvas-panels";
          }
          if (
            norm.includes("PropertiesPanel") ||
            norm.includes("EdgePropertiesForm") ||
            norm.includes("AnnotationPropertiesForm") ||
            norm.includes("NodePostureSection") ||
            norm.includes("postureRegistry")
          ) {
            return "inspector-panel";
          }
          if (norm.includes("CanvasMiniMap")) return "canvas-minimap";
          if (norm.includes("QuickSearchModal")) return "modal-search";
          if (norm.includes("VersionHistoryModal")) return "modal-history";
          if (norm.includes("McpApprovalInboxModal")) return "modal-inbox";
          if (norm.includes("/src/components/tour/")) return "modal-tour";
          if (
            norm.includes("IacImportPreviewModal") ||
            norm.includes("importClassifier") ||
            norm.includes("iacImportWorkflow")
          ) {
            return "modal-import";
          }
          if (
            norm.includes("ModalShell") ||
            norm.includes("SpecEditorModal") ||
            norm.includes("SpecCoverageSummary") ||
            norm.includes("WorkspaceOverlays") ||
            norm.includes("ConflictResolutionModal") ||
            norm.includes("ShortcutsModal") ||
            norm.includes("CanvasPreviewBanner") ||
            norm.includes("InlineRenameInput") ||
            norm.includes("specTemplates") ||
            norm.includes("autofixPreview")
          ) {
            return "workspace-overlays";
          }
          if (
            norm.includes("clipboardAlign") ||
            norm.includes("alignDistribute") ||
            norm.includes("clipboardSnapshot") ||
            norm.includes("canvasMutationActions") ||
            norm.includes("annotationActions") ||
            norm.includes("aiArchitectActions") ||
            norm.includes("mcpInboxActions") ||
            norm.includes("documentMutationActions") ||
            norm.includes("topologyPatchBuilder") ||
            norm.includes("pinPatchBuilder") ||
            norm.includes("edgeWaypointBuilder") ||
            norm.includes("documentWriteApi") ||
            norm.includes("aiApi") ||
            norm.includes("artifactDownload") ||
            norm.includes("ToolsDropdown")
          ) {
            return "lazy-mutations";
          }
          if (
            norm.includes("/src/api/governanceApi") ||
            norm.includes("/src/components/governance/")
          ) {
            return "workbench-governance";
          }
          if (
            norm.includes("/src/api/workbenchApi") ||
            norm.includes("WorkbenchRouter") ||
            norm.includes("/src/components/workbench/")
          ) {
            return "workbench-views";
          }
          if (
            norm.includes("/src/assets/logo.svg") ||
            norm.endsWith("/src/hooks/useAwsIcon.ts") ||
            norm.endsWith("/src/hooks/useOutsideClick.ts") ||
            norm.endsWith("/src/hooks/useMcpInbox.ts") ||
            norm.endsWith("/src/hooks/useVersionHistory.ts") ||
            norm.endsWith("/src/components/SvgIcon.tsx") ||
            norm.endsWith("/src/components/ToastStack.tsx") ||
            norm.includes("viewportInteraction") ||
            norm.includes("/src/canvas/viewModel") ||
            norm.includes("/src/canvas/rustEdgePath") ||
            norm.includes("/src/canvas/containerPresentation") ||
            norm.includes("/src/canvas/edgeHandles") ||
            norm.includes("/src/canvas/docHelpers") ||
            norm.includes("/src/api/")
          ) {
            return "canvas-adapter";
          }
          if (
            norm.includes("AiModelsSidebar") ||
            norm.includes("AddModelForm") ||
            norm.includes("ModelCard") ||
            norm.includes("ProviderPresetPicker")
          ) {
            return "ai-models";
          }
          if (norm.includes("/src/components/ai/")) return "ai-drawer";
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
