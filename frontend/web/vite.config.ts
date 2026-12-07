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
          if (norm.includes("lucide-react")) return "icons-vendor";
          if (
            norm.includes("PageTabsBar") ||
            norm.includes("SelectionAlignBar") ||
            norm.includes("QuickConnectPicker") ||
            norm.includes("QuickSearchModal") ||
            norm.includes("PropertiesPanel") ||
            norm.includes("EdgePropertiesForm") ||
            norm.includes("VersionHistoryModal") ||
            norm.includes("CatalogSidebar") ||
            norm.includes("LeftPanelDrawer") ||
            norm.includes("WelcomeEmptyState") ||
            norm.includes("DocumentDropdown") ||
            norm.includes("SampleDropdown") ||
            norm.includes("SpecEditorModal")
          ) {
            return "canvas-panels";
          }
          if (
            norm.includes("importClassifier") ||
            norm.includes("iacImportWorkflow") ||
            norm.includes("IacImportPreviewModal")
          ) {
            return "iac-import";
          }
          if (norm.includes("autofixPreview")) return "workbench-views";
          if (norm.includes("clipboardAlign")) return "clipboard-ops";
          if (
            norm.endsWith("/src/hooks/useAwsIcon.ts") ||
            norm.endsWith("/src/hooks/useOutsideClick.ts") ||
            norm.endsWith("/src/hooks/useSessionModels.ts") ||
            norm.endsWith("/src/hooks/useToastQueue.ts") ||
            norm.endsWith("/src/hooks/useMcpInbox.ts") ||
            norm.endsWith("/src/hooks/useConflictRecovery.ts") ||
            norm.endsWith("/src/hooks/useVersionHistory.ts") ||
            norm.endsWith("/src/hooks/useDocumentLifecycleActions.ts") ||
            norm.endsWith("/src/hooks/usePreviewCoordinator.ts") ||
            norm.endsWith("/src/hooks/useCanvasEdgeMutations.ts") ||
            norm.includes("/src/canvas/")
          ) {
            return "canvas-adapter";
          }
          if (norm.includes("tauriTransport") || norm.includes("tauriRouteHandlers")) {
            return "tauri-transport";
          }
          if (norm.includes("artifactDownload")) return "artifact-download";
          if (norm.includes("governanceApi") || norm.includes("workbenchApi")) return "workbench-views";
          if (norm.includes("/src/api/")) return "api-client";
          if (
            norm.includes("WorkbenchRouter") ||
            norm.includes("/src/components/workbench/") ||
            norm.includes("/src/components/governance/")
          ) {
            return "workbench-views";
          }
          if (
            norm.includes("AiModelsSidebar") ||
            norm.includes("AddModelForm") ||
            norm.includes("ModelCard") ||
            norm.includes("ProviderPresetPicker")
          ) {
            return "ai-models";
          }
          if (norm.includes("CanvasPreviewBanner")) return "preview-banner";
          if (norm.includes("InlineRenameInput")) return "inline-rename";
          if (norm.includes("McpApprovalInboxModal")) return "mcp-inbox";
          if (norm.includes("IacImportPreviewModal")) return "iac-import";
          if (norm.includes("ConflictResolutionModal")) return "conflict-dialog";
          if (norm.includes("ShortcutsModal")) return "shortcuts-modal";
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
