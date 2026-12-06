import { defineConfig } from "vitest/config";
import react from "@vitejs/plugin-react";
import tailwindcss from "@tailwindcss/vite";

export default defineConfig({
  plugins: [react(), tailwindcss()],
  build: {
    rollupOptions: {
      output: {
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
          if (norm.includes("PageTabsBar") || norm.includes("SelectionAlignBar")) {
            return "canvas-pro";
          }
          if (norm.includes("/src/canvas/")) return "canvas-adapter";
          if (norm.includes("/src/api/")) return "api-client";
          if (
            norm.includes("/src/components/workbench/") ||
            norm.includes("/src/components/governance/")
          ) {
            return "workbench-views";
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
