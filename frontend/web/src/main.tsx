import React from "react";
import { createRoot } from "react-dom/client";
import "./index.css";
import { App } from "./App";

class RootErrorBoundary extends React.Component<
  { children: React.ReactNode },
  { error: Error | null }
> {
  state: { error: Error | null } = { error: null };

  static getDerivedStateFromError(error: Error) {
    return { error };
  }

  render() {
    if (this.state.error) {
      return (
        <div className="flex h-screen w-screen flex-col items-center justify-center bg-slate-50 p-6 text-slate-900">
          <div className="max-w-lg rounded-xl border border-red-200 bg-white p-5 shadow-sm">
            <h1 className="text-sm font-bold text-red-700">prompt2aws UI Error</h1>
            <p className="mt-2 font-mono text-xs text-slate-700">{this.state.error.message}</p>
            <button
              type="button"
              onClick={() => {
                window.location.hash = "";
                window.location.reload();
              }}
              className="mt-4 rounded bg-[#232F3E] px-3 py-1.5 text-xs font-semibold text-white hover:bg-slate-700"
            >
              Reload Workspace
            </button>
          </div>
        </div>
      );
    }
    return this.props.children;
  }
}

const rootEl = document.getElementById("root");
if (rootEl) {
  createRoot(rootEl).render(
    <React.StrictMode>
      <RootErrorBoundary>
        <App />
      </RootErrorBoundary>
    </React.StrictMode>
  );
}
