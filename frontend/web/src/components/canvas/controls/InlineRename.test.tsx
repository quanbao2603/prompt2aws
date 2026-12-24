import React from "react";
import { createPortal } from "react-dom";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { Position, ReactFlowProvider } from "@xyflow/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import { AwsContainerNode } from "../nodes/AwsContainerNode";
import { AwsServiceNode } from "../nodes/AwsServiceNode";
import { CanvasInteractionContext, DEFAULT_CANVAS_INTERACTION } from "../canvasContext";
import { OrthogonalRustEdge } from "../nodes/OrthogonalRustEdge";

vi.mock("@xyflow/react", async (importOriginal) => {
  const actual = await importOriginal<typeof import("@xyflow/react")>();
  return {
    ...actual,
    EdgeLabelRenderer: ({ children }: { children: React.ReactNode }) =>
      createPortal(<div data-testid="edge-label-portal">{children}</div>, document.body)
  };
});

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

describe("Wave WLP-6C: Double-Click Inline Rename", () => {
  it("inline renames node, container, and edge (including empty-label edge), blocks Backspace bubbling, preserves edge click, and disables during preview", async () => {
    const onRenameNode = vi.fn();
    const onRenameContainer = vi.fn();
    const onRenameEdge = vi.fn();
    const parentKeyDown = vi.fn();
    const onEdgeParentClick = vi.fn();

    const { rerender } = render(
      <div onKeyDown={parentKeyDown}>
        <ReactFlowProvider>
          <CanvasInteractionContext.Provider
            value={{
              ...DEFAULT_CANVAS_INTERACTION,
              theme: "light",
              resolvedTheme: "light",
              inlineRename: { busy: false, disabled: false, onRenameNode, onRenameContainer, onRenameEdge }
            }}
          >
              <AwsServiceNode
                id="alb"
                type="awsService"
                positionAbsoluteX={60}
                positionAbsoluteY={90}
                zIndex={1}
                isConnectable
                dragging={false}
                selectable
                deletable
                draggable
                selected={false}
                data={{ label: "ALB", slug: "alb" }}
              />
              <AwsContainerNode
                id="vpc_1"
                type="awsContainer"
                positionAbsoluteX={20}
                positionAbsoluteY={20}
                zIndex={0}
                isConnectable={false}
                dragging={false}
                selectable
                deletable
                draggable
                selected={false}
                data={{ label: "Main VPC", kind: "vpc", headerHeight: 28 }}
              />
              <svg>
                <g onClick={onEdgeParentClick}>
                  <OrthogonalRustEdge
                    id="e_empty"
                    source="alb"
                    target="ecs"
                    sourceX={124}
                    sourceY={122}
                    targetX={240}
                    targetY={122}
                    sourcePosition={Position.Right}
                    targetPosition={Position.Left}
                    data={{ points: [{ x: 124, y: 122 }, { x: 240, y: 122 }], label: "" }}
                  />
                </g>
              </svg>
          </CanvasInteractionContext.Provider>
        </ReactFlowProvider>
      </div>
    );

    // Single-click on edge hit path preserves selection bubbling without opening rename input.
    fireEvent.click(screen.getByTestId("edge-rename-hit-e_empty"));
    expect(onEdgeParentClick).toHaveBeenCalledTimes(1);
    expect(screen.queryByTestId("edge-rename-input-e_empty")).toBeNull();

    // Node double-click -> nodrag nopan input, Backspace does NOT bubble, Enter emits onRenameNode.
    fireEvent.doubleClick(screen.getByTestId("node-label-alb"));
    const nodeInput = (await screen.findByTestId("node-rename-input-alb")) as HTMLInputElement;
    expect(nodeInput.className).toContain("nodrag");
    expect(nodeInput.className).toContain("nopan");
    fireEvent.keyDown(nodeInput, { key: "Backspace" });
    expect(parentKeyDown).not.toHaveBeenCalled();
    fireEvent.change(nodeInput, { target: { value: "Edge ALB" } });
    fireEvent.keyDown(nodeInput, { key: "Enter" });
    expect(onRenameNode).toHaveBeenCalledWith("alb", "Edge ALB");

    // Container double-click -> Escape cancels without emit, Enter emits onRenameContainer.
    fireEvent.doubleClick(screen.getByTestId("container-label-vpc_1"));
    const contInput = (await screen.findByTestId("container-rename-input-vpc_1")) as HTMLInputElement;
    fireEvent.keyDown(contInput, { key: "Escape" });
    expect(onRenameContainer).not.toHaveBeenCalled();

    fireEvent.doubleClick(screen.getByTestId("container-label-vpc_1"));
    const contInput2 = (await screen.findByTestId("container-rename-input-vpc_1")) as HTMLInputElement;
    fireEvent.change(contInput2, { target: { value: "Prod VPC" } });
    fireEvent.keyDown(contInput2, { key: "Enter" });
    expect(onRenameContainer).toHaveBeenCalledWith("vpc_1", "Prod VPC");

    // Empty-label edge double-click on hit path -> opens nodrag nopan input and commits.
    fireEvent.doubleClick(screen.getByTestId("edge-rename-hit-e_empty"));
    const edgeInput = (await screen.findByTestId("edge-rename-input-e_empty")) as HTMLInputElement;
    expect(edgeInput.className).toContain("nodrag");
    expect(edgeInput.className).toContain("nopan");
    fireEvent.keyDown(edgeInput, { key: "Backspace" });
    expect(parentKeyDown).not.toHaveBeenCalled();
    fireEvent.change(edgeInput, { target: { value: "gRPC" } });
    fireEvent.keyDown(edgeInput, { key: "Enter" });
    expect(onRenameEdge).toHaveBeenCalledWith("e_empty", "gRPC");

    // Disabled during preview -> double-click does NOT open input.
    rerender(
      <div onKeyDown={parentKeyDown}>
        <ReactFlowProvider>
          <CanvasInteractionContext.Provider
            value={{
              ...DEFAULT_CANVAS_INTERACTION,
              theme: "light",
              resolvedTheme: "light",
              inlineRename: { busy: false, disabled: true, onRenameNode, onRenameContainer, onRenameEdge }
            }}
          >
              <AwsServiceNode
                id="alb"
                type="awsService"
                positionAbsoluteX={60}
                positionAbsoluteY={90}
                zIndex={1}
                isConnectable
                dragging={false}
                selectable
                deletable
                draggable
                selected={false}
                data={{ label: "ALB", slug: "alb" }}
              />
          </CanvasInteractionContext.Provider>
        </ReactFlowProvider>
      </div>
    );
    fireEvent.doubleClick(screen.getByTestId("node-label-alb"));
    expect(screen.queryByTestId("node-rename-input-alb")).toBeNull();
  });
});
