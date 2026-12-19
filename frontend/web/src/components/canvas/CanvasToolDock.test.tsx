import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import { CanvasToolDock } from "./CanvasToolDock";

afterEach(() => cleanup());

describe("CanvasToolDock hover tooltips", () => {
  it("attaches custom data-tooltip labels to all enabled and disabled dock tools without native title duplication", () => {
    render(
      <CanvasToolDock
        leftPanel={null}
        showMiniMap={false}
        snapToGrid={false}
        hasSelection={false}
        hasActiveDoc={true}
        canUndo={true}
        canRedo={false}
        busy={false}
        onToggleLeftPanel={vi.fn()}
        onAddAnnotation={vi.fn()}
        onUndo={vi.fn()}
        onRedo={vi.fn()}
        onDeleteSelected={vi.fn()}
        onAutoLayout={vi.fn()}
        onClearPinsAutoLayout={vi.fn()}
        onFitView={vi.fn()}
        onToggleSnapToGrid={vi.fn()}
        onToggleMiniMap={vi.fn()}
      />
    );

    const dock = screen.getByTestId("canvas-tool-dock");
    const buttons = dock.querySelectorAll("button.p2a-dock-btn");
    expect(buttons.length).toBe(9);

    for (const btn of buttons) {
      expect(btn.getAttribute("title")).toBeNull();
      const wrapper = btn.closest(".p2a-dock-item");
      expect(wrapper).toBeTruthy();
      expect(wrapper?.getAttribute("data-tooltip")?.trim().length).toBeGreaterThan(0);
    }

    expect(screen.getByTestId("dock-panel").closest(".p2a-dock-item")?.getAttribute("data-tooltip")).toBe("Panels");
    expect(screen.getByTestId("dock-tools").closest(".p2a-dock-item")?.getAttribute("data-tooltip")).toBe("Setting");
    expect(screen.getByTestId("dock-tools").hasAttribute("disabled")).toBe(false);
    expect(screen.queryByTestId("dock-catalog")).toBeNull();
    expect(screen.queryByTestId("dock-outline")).toBeNull();
    expect(screen.queryByTestId("dock-auto-layout")).toBeNull();

    // Disabled buttons (Redo, Delete) still expose hover tooltips on their wrapper.
    expect(screen.getByRole("button", { name: "Redo" }).hasAttribute("disabled")).toBe(true);
    expect(screen.getByRole("button", { name: "Redo" }).closest(".p2a-dock-item")?.getAttribute("data-tooltip")).toBe(
      "Redo (Ctrl+Y)"
    );
  });

  it("hides the Add Annotation tooltip while the annotation popup menu is open", () => {
    render(
      <CanvasToolDock
        leftPanel={null}
        showMiniMap={true}
        snapToGrid={true}
        hasSelection={true}
        hasActiveDoc={true}
        canUndo={false}
        canRedo={false}
        busy={false}
        onToggleLeftPanel={vi.fn()}
        onAddAnnotation={vi.fn()}
        onUndo={vi.fn()}
        onRedo={vi.fn()}
        onDeleteSelected={vi.fn()}
        onAutoLayout={vi.fn()}
        onClearPinsAutoLayout={vi.fn()}
        onFitView={vi.fn()}
        onToggleSnapToGrid={vi.fn()}
        onToggleMiniMap={vi.fn()}
      />
    );

    const addAnnBtn = screen.getByTestId("dock-add-annotation");
    const wrapper = addAnnBtn.closest(".p2a-dock-item");
    expect(wrapper?.getAttribute("data-tooltip")).toBe("Add Annotation");

    fireEvent.click(addAnnBtn);
    expect(wrapper?.getAttribute("data-tooltip")).toBeNull();
  });

  it("opens Panels popover with AWS Catalog and Outline entries, hides tooltip while open, and dispatches selection", () => {
    const onToggleLeftPanel = vi.fn();
    render(
      <CanvasToolDock
        leftPanel={null}
        showMiniMap={false}
        snapToGrid={false}
        hasSelection={false}
        hasActiveDoc={true}
        canUndo={false}
        canRedo={false}
        busy={false}
        onToggleLeftPanel={onToggleLeftPanel}
        onAddAnnotation={vi.fn()}
        onUndo={vi.fn()}
        onRedo={vi.fn()}
        onDeleteSelected={vi.fn()}
        onAutoLayout={vi.fn()}
        onClearPinsAutoLayout={vi.fn()}
        onFitView={vi.fn()}
        onToggleSnapToGrid={vi.fn()}
        onToggleMiniMap={vi.fn()}
      />
    );

    const panelBtn = screen.getByTestId("dock-panel");
    const wrapper = panelBtn.closest(".p2a-dock-item");
    expect(wrapper?.getAttribute("data-tooltip")).toBe("Panels");
    expect(screen.queryByTestId("panel-menu")).toBeNull();

    fireEvent.click(panelBtn);
    expect(screen.getByTestId("panel-menu")).toBeTruthy();
    expect(wrapper?.getAttribute("data-tooltip")).toBeNull();
    expect(screen.getByTestId("panel-menu-catalog").textContent).toContain("AWS Catalog");
    expect(screen.getByTestId("panel-menu-outline").textContent).toContain("Outline");

    fireEvent.click(screen.getByTestId("panel-menu-catalog"));
    expect(onToggleLeftPanel).toHaveBeenCalledWith("catalog");
    expect(screen.queryByTestId("panel-menu")).toBeNull();

    fireEvent.click(panelBtn);
    fireEvent.click(screen.getByTestId("panel-menu-outline"));
    expect(onToggleLeftPanel).toHaveBeenCalledWith("outline");
    expect(screen.queryByTestId("panel-menu")).toBeNull();
  });

  it("groups Auto Layout, Clear Pins, Fit View and MCP Endpoint inside the unlocked Setting popover", () => {
    const onAutoLayout = vi.fn();
    const onClearPinsAutoLayout = vi.fn();
    const onFitView = vi.fn();
    const onThemeChange = vi.fn();
    const onOpenMcpToken = vi.fn();
    render(
      <CanvasToolDock
        leftPanel={null}
        showMiniMap={false}
        snapToGrid={false}
        hasSelection={false}
        hasActiveDoc={true}
        canUndo={false}
        canRedo={false}
        busy={false}
        theme="system"
        onThemeChange={onThemeChange}
        onToggleLeftPanel={vi.fn()}
        onAddAnnotation={vi.fn()}
        onUndo={vi.fn()}
        onRedo={vi.fn()}
        onDeleteSelected={vi.fn()}
        onAutoLayout={onAutoLayout}
        onClearPinsAutoLayout={onClearPinsAutoLayout}
        onFitView={onFitView}
        onToggleSnapToGrid={vi.fn()}
        onToggleMiniMap={vi.fn()}
        onOpenMcpToken={onOpenMcpToken}
      />
    );

    const toolsBtn = screen.getByTestId("dock-tools");
    const wrapper = toolsBtn.closest(".p2a-dock-item");
    expect(wrapper?.getAttribute("data-tooltip")).toBe("Setting");

    fireEvent.click(toolsBtn);
    expect(screen.getByTestId("tools-menu")).toBeTruthy();
    expect(wrapper?.getAttribute("data-tooltip")).toBeNull();
    expect(screen.queryByTestId("dock-inspector")).toBeNull();
    expect(screen.getByRole("radiogroup", { name: "Canvas theme" })).toBeTruthy();
    const mcpButton = screen.getByTestId("settings-mcp-token-btn");
    expect(mcpButton.textContent).toContain("MCP HTTP Endpoint & Token");
    fireEvent.click(mcpButton);
    expect(onOpenMcpToken).toHaveBeenCalledTimes(1);
    expect(screen.queryByTestId("tools-menu")).toBeNull();
    fireEvent.click(toolsBtn);

    fireEvent.click(screen.getByRole("radio", { name: "Light" }));
    expect(onThemeChange).toHaveBeenCalledWith("light");
    expect(screen.getByTestId("tools-menu")).toBeTruthy();

    fireEvent.click(screen.getByTestId("dock-auto-layout"));
    expect(onAutoLayout).toHaveBeenCalledTimes(1);
    expect(screen.queryByTestId("tools-menu")).toBeNull();

    fireEvent.click(toolsBtn);
    fireEvent.click(screen.getByTestId("clear-pins-btn"));
    expect(onClearPinsAutoLayout).toHaveBeenCalledTimes(1);

    fireEvent.click(toolsBtn);
    fireEvent.click(screen.getByTestId("dock-fit-view"));
    expect(onFitView).toHaveBeenCalledTimes(1);
  });

  it("renders Tour Guide directly above MCP HTTP Endpoint & Token inside tools-menu, closes menu on click, and exposes spotlight dock groups", () => {
    const onStartTour = vi.fn();
    const onOpenMcpToken = vi.fn();
    render(
      <CanvasToolDock
        leftPanel={null}
        showMiniMap={false}
        snapToGrid={false}
        hasSelection={true}
        hasActiveDoc={true}
        canUndo={true}
        canRedo={false}
        busy={false}
        theme="system"
        onThemeChange={vi.fn()}
        onToggleLeftPanel={vi.fn()}
        onAddAnnotation={vi.fn()}
        onUndo={vi.fn()}
        onRedo={vi.fn()}
        onDeleteSelected={vi.fn()}
        onAutoLayout={vi.fn()}
        onClearPinsAutoLayout={vi.fn()}
        onFitView={vi.fn()}
        onToggleSnapToGrid={vi.fn()}
        onToggleMiniMap={vi.fn()}
        onStartTour={onStartTour}
        onOpenMcpToken={onOpenMcpToken}
      />
    );

    const editGroup = screen.getByTestId("dock-edit-group");
    expect(within(editGroup).getByRole("button", { name: "Undo" })).toBeTruthy();
    expect(within(editGroup).getByRole("button", { name: "Redo" })).toBeTruthy();
    expect(within(editGroup).getByTestId("dock-delete")).toBeTruthy();

    const viewGroup = screen.getByTestId("dock-view-group");
    expect(within(viewGroup).getByTestId("snap-grid-toggle")).toBeTruthy();
    expect(within(viewGroup).getByTestId("dock-minimap")).toBeTruthy();

    fireEvent.click(screen.getByTestId("dock-tools"));
    const toolsMenu = screen.getByTestId("tools-menu");
    const tourBtn = within(toolsMenu).getByTestId("dock-tour-guide");
    const mcpBtn = within(toolsMenu).getByTestId("settings-mcp-token-btn");

    expect(tourBtn.textContent).toContain("Tour Guide");
    expect(tourBtn.nextElementSibling).toBe(mcpBtn);
    expect(within(toolsMenu).queryByTestId("dock-inspector")).toBeNull();
    const items = within(toolsMenu).getAllByRole("menuitem");
    expect(items.indexOf(tourBtn)).toBeGreaterThan(-1);
    expect(items.indexOf(mcpBtn)).toBe(items.indexOf(tourBtn) + 1);

    fireEvent.click(tourBtn);
    expect(onStartTour).toHaveBeenCalledTimes(1);
    expect(screen.queryByTestId("tools-menu")).toBeNull();
  });
});
