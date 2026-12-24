import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import ts from "typescript";
import { describe, expect, it } from "vitest";

const WEB_ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");

function readWebFile(relPath) {
  return fs.readFileSync(path.join(WEB_ROOT, relPath), "utf8");
}

function getInterfaceMemberNames(relPath, interfaceName) {
  const src = readWebFile(relPath);
  const sf = ts.createSourceFile(relPath, src, ts.ScriptTarget.Latest, true, ts.ScriptKind.TSX);
  const names = [];
  const visit = (node) => {
    if (ts.isInterfaceDeclaration(node) && node.name.text === interfaceName) {
      for (const m of node.members) {
        if ((ts.isPropertySignature(m) || ts.isMethodSignature(m)) && ts.isIdentifier(m.name)) {
          names.push(m.name.text);
        }
      }
    }
    ts.forEachChild(node, visit);
  };
  visit(sf);
  return names;
}

describe("Wave S4-4 AST & architectural invariants", () => {
  it("eliminates cbRef in useWorkbenchState/useWorkspaceDocs and caps component prop counts", () => {
    expect(readWebFile("src/hooks/useWorkbenchState.ts")).not.toContain("cbRef");
    expect(readWebFile("src/hooks/document/useWorkspaceDocs.ts")).not.toContain("cbRef");
    expect(getInterfaceMemberNames("src/components/canvas/ArchitectureCanvas.tsx", "ArchitectureCanvasProps").length).toBeLessThanOrEqual(12);
    expect(getInterfaceMemberNames("src/components/canvas/CanvasViewport.tsx", "CanvasViewportProps").length).toBeLessThanOrEqual(10);
    expect(getInterfaceMemberNames("src/components/toolbar/TopToolbar.tsx", "TopToolbarProps").length).toBeLessThanOrEqual(10);
    expect(getInterfaceMemberNames("src/components/ai/AiAssistantDrawer.tsx", "AiAssistantDrawerProps").length).toBeLessThanOrEqual(10);
    expect(getInterfaceMemberNames("src/hooks/document/useDocumentActions.ts", "UseDocumentActionsOptions").length).toBeLessThanOrEqual(10);
  });

  it("narrows WorkspaceOverlaysProps and LeftPanelDrawerProps without ws god object", () => {
    const overlaysProps = getInterfaceMemberNames("src/components/shell/WorkspaceOverlays.tsx", "WorkspaceOverlaysProps");
    const leftPanelProps = getInterfaceMemberNames("src/components/shell/LeftPanelDrawer.tsx", "LeftPanelDrawerProps");
    expect(overlaysProps).not.toContain("ws");
    expect(leftPanelProps).not.toContain("ws");
    expect(readWebFile("src/components/shell/WorkspaceOverlays.tsx")).not.toContain("useWorkspaceDocs");
    expect(readWebFile("src/components/shell/LeftPanelDrawer.tsx")).not.toContain("useWorkspaceDocs");
  });

  it("consolidates 9 nested canvas providers into CanvasInteractionContext + CanvasSelectionContext", () => {
    const canvasCtxSrc = readWebFile("src/components/canvas/canvasContext.ts");
    expect(canvasCtxSrc).toContain("CanvasInteractionContext");
    expect(canvasCtxSrc).toContain("CanvasSelectionContext");
    for (const legacyCtx of [
      "CanvasIconContext",
      "CanvasThemeContext",
      "CanvasResizeContext",
      "CanvasAnnotationResizeContext",
      "CanvasQuickConnectContext",
      "CanvasServiceMetadataContext",
      "CanvasInlineRenameContext",
      "CanvasEdgeSelectContext"
    ]) {
      expect(canvasCtxSrc).not.toContain(legacyCtx);
    }
    expect(readWebFile("src/components/canvas/nodes/OrthogonalRustEdge.tsx")).not.toContain("CanvasEdgeRouteContext");
  });

  it("removes duplicated limits and prompt presets from UI components", () => {
    expect(readWebFile("src/components/governance/FindingsView.tsx")).not.toContain("export function buildFindingAiPatchPrompt");
    expect(readWebFile("src/components/governance/drift/DriftView.tsx")).not.toContain("512 * 1024");
    expect(readWebFile("src/canvas/import/importClassifier.ts")).not.toContain("2 * 1024 * 1024");
    expect(readWebFile("src/components/governance/drift/DriftView.tsx")).toContain("api/limits");
    expect(readWebFile("src/canvas/import/importClassifier.ts")).toContain("api/limits");
  });
});
