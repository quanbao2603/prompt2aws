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
        onToggleMiniMap={vi.fn()}
      />
    );

    const dock = screen.getByTestId("canvas-tool-dock");
    const buttons = dock.querySelectorAll("button.p2a-dock-btn");
    expect(buttons.length).toBe(6);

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

  it("places AI Architect and Ask AI together inside panel-menu dock-ai-group with distinct icons, micro-labels, and click dispatch", async () => {
    const onToggleAskPanel = vi.fn();
    render(
      <CanvasToolDock
        leftPanel={null}
        askPanelOpen={true}
        onToggleAskPanel={onToggleAskPanel}
        showMiniMap={false}
        hasSelection={false}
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
        onFitView={vi.fn()}
        onToggleMiniMap={vi.fn()}
      />
    );

    const dock = screen.getByTestId("canvas-tool-dock");
    expect(dock.querySelectorAll("button.p2a-dock-btn").length).toBe(6);

    const panelBtn = screen.getByTestId("dock-panel");
    expect(panelBtn.getAttribute("aria-pressed")).toBe("true");
    fireEvent.click(panelBtn);

    const panelMenu = await screen.findByTestId("panel-menu");
    const aiGroup = within(panelMenu).getByTestId("dock-ai-group");
    const aiBtn = within(aiGroup).getByTestId("dock-ai");
    const askBtn = within(aiGroup).getByTestId("dock-ask-ai");

    expect(aiBtn.textContent).toContain("AI Architect");
    expect(aiBtn.textContent).toContain("Build");
    expect(askBtn.textContent).toContain("Ask AI");
    expect(askBtn.textContent).toContain("Ask");
    expect(askBtn.getAttribute("aria-current")).toBe("true");

    const aiPath = aiBtn.querySelector("path")?.getAttribute("d");
    const askPath = askBtn.querySelector("path")?.getAttribute("d");
    expect(aiPath).toBeTruthy();
    expect(askPath).toBeTruthy();
    expect(aiPath).not.toBe(askPath);

    fireEvent.click(askBtn);
    expect(onToggleAskPanel).toHaveBeenCalledTimes(1);
    expect(screen.queryByTestId("panel-menu")).toBeNull();
  });

  it("expands Add Annotation inline inside panel-menu and dispatches picked kind", async () => {
    const onAddAnnotation = vi.fn();
    render(
      <CanvasToolDock
        leftPanel={null}
        showMiniMap={true}
        hasSelection={true}
        hasActiveDoc={true}
        canUndo={false}
        canRedo={false}
        busy={false}
        onToggleLeftPanel={vi.fn()}
        onAddAnnotation={onAddAnnotation}
        onUndo={vi.fn()}
        onRedo={vi.fn()}
        onDeleteSelected={vi.fn()}
        onAutoLayout={vi.fn()}
        onClearPinsAutoLayout={vi.fn()}
        onFitView={vi.fn()}
        onToggleMiniMap={vi.fn()}
      />
    );

    fireEvent.click(screen.getByTestId("dock-panel"));
    const addAnnBtn = await screen.findByTestId("dock-add-annotation");
    expect(addAnnBtn.getAttribute("aria-expanded")).toBe("false");
    expect(screen.queryByTestId("annotation-add-menu")).toBeNull();

    fireEvent.click(addAnnBtn);
    expect(addAnnBtn.getAttribute("aria-expanded")).toBe("true");
    expect(screen.getByTestId("annotation-add-menu")).toBeTruthy();
    expect(screen.getByTestId("add-annotation-note")).toBeTruthy();
    expect(screen.getByTestId("add-annotation-callout")).toBeTruthy();
    expect(screen.getByTestId("add-annotation-legend")).toBeTruthy();

    fireEvent.click(screen.getByTestId("add-annotation-legend"));
    expect(onAddAnnotation).toHaveBeenCalledWith("legend");
    expect(screen.queryByTestId("panel-menu")).toBeNull();
  });

  it("opens Panels popover with AI Architect, Ask AI, AWS Catalog, Outline, Annotation and Import from AWS entries, hides tooltip while open, and dispatches selection", async () => {
    const onToggleLeftPanel = vi.fn();
    const onOpenAwsImport = vi.fn();
    render(
      <CanvasToolDock
        leftPanel={null}
        showMiniMap={false}
        hasSelection={false}
        hasActiveDoc={true}
        canUndo={false}
        canRedo={false}
        busy={false}
        onToggleLeftPanel={onToggleLeftPanel}
        onAddAnnotation={vi.fn()}
        onOpenAwsImport={onOpenAwsImport}
        onUndo={vi.fn()}
        onRedo={vi.fn()}
        onDeleteSelected={vi.fn()}
        onAutoLayout={vi.fn()}
        onClearPinsAutoLayout={vi.fn()}
        onFitView={vi.fn()}
        onToggleMiniMap={vi.fn()}
      />
    );

    const panelBtn = screen.getByTestId("dock-panel");
    const wrapper = panelBtn.closest(".p2a-dock-item");
    expect(wrapper?.getAttribute("data-tooltip")).toBe("Panels");
    expect(screen.queryByTestId("panel-menu")).toBeNull();

    fireEvent.click(panelBtn);
    const menu = await screen.findByTestId("panel-menu");
    expect(wrapper?.getAttribute("data-tooltip")).toBeNull();
    expect(within(menu).getByTestId("dock-ai")).toBeTruthy();
    expect(within(menu).getByTestId("panel-menu-catalog").textContent).toContain("AWS Catalog");
    expect(within(menu).getByTestId("panel-menu-outline").textContent).toContain("Outline");
    expect(within(menu).getByTestId("dock-add-annotation").textContent).toContain("Add Annotation");
    expect(within(menu).getByTestId("dock-aws-import").textContent).toContain("Import from AWS");

    fireEvent.click(screen.getByTestId("panel-menu-catalog"));
    expect(onToggleLeftPanel).toHaveBeenCalledWith("catalog");
    expect(screen.queryByTestId("panel-menu")).toBeNull();

    fireEvent.click(panelBtn);
    fireEvent.click(await screen.findByTestId("panel-menu-outline"));
    expect(onToggleLeftPanel).toHaveBeenCalledWith("outline");
    expect(screen.queryByTestId("panel-menu")).toBeNull();

    fireEvent.click(panelBtn);
    fireEvent.click(await screen.findByTestId("dock-ai"));
    expect(onToggleLeftPanel).toHaveBeenCalledWith("ai");
    expect(screen.queryByTestId("panel-menu")).toBeNull();

    fireEvent.click(panelBtn);
    fireEvent.click(await screen.findByTestId("dock-aws-import"));
    expect(onOpenAwsImport).toHaveBeenCalledTimes(1);
    expect(screen.queryByTestId("panel-menu")).toBeNull();
  });

  it("groups Auto Layout, Clear Pins, Fit View and MCP Endpoint inside the unlocked Setting popover", async () => {
    const onAutoLayout = vi.fn();
    const onClearPinsAutoLayout = vi.fn();
    const onFitView = vi.fn();
    const onThemeChange = vi.fn();
    const onOpenMcpToken = vi.fn();
    render(
      <CanvasToolDock
        leftPanel={null}
        showMiniMap={false}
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
        onToggleMiniMap={vi.fn()}
        onOpenMcpToken={onOpenMcpToken}
      />
    );

    const toolsBtn = screen.getByTestId("dock-tools");
    const wrapper = toolsBtn.closest(".p2a-dock-item");
    expect(wrapper?.getAttribute("data-tooltip")).toBe("Setting");

    fireEvent.click(toolsBtn);
    expect(await screen.findByTestId("tools-menu")).toBeTruthy();
    expect(wrapper?.getAttribute("data-tooltip")).toBeNull();
    expect(screen.queryByTestId("dock-inspector")).toBeNull();
    expect(screen.getByRole("radiogroup", { name: "Canvas theme" })).toBeTruthy();
    const mcpButton = screen.getByTestId("settings-mcp-token-btn");
    expect(mcpButton.textContent).toContain("MCP HTTP Endpoint & Token");
    fireEvent.click(mcpButton);
    expect(onOpenMcpToken).toHaveBeenCalledTimes(1);
    expect(screen.queryByTestId("tools-menu")).toBeNull();
    fireEvent.click(toolsBtn);

    fireEvent.click(await screen.findByRole("radio", { name: "Light" }));
    expect(onThemeChange).toHaveBeenCalledWith("light");
    expect(screen.getByTestId("tools-menu")).toBeTruthy();

    fireEvent.click(screen.getByTestId("dock-auto-layout"));
    expect(onAutoLayout).toHaveBeenCalledTimes(1);
    expect(screen.queryByTestId("tools-menu")).toBeNull();

    fireEvent.click(toolsBtn);
    fireEvent.click(await screen.findByTestId("clear-pins-btn"));
    expect(onClearPinsAutoLayout).toHaveBeenCalledTimes(1);

    fireEvent.click(toolsBtn);
    fireEvent.click(await screen.findByTestId("dock-fit-view"));
    expect(onFitView).toHaveBeenCalledTimes(1);
  });

  it("renders Tour Guide directly on the dock rail above Setting outside tools-menu, closes menus on click, and exposes spotlight dock groups", async () => {
    const onStartTour = vi.fn();
    const onOpenMcpToken = vi.fn();
    render(
      <CanvasToolDock
        leftPanel={null}
        showMiniMap={false}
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
    expect(within(viewGroup).queryByTestId("snap-grid-toggle")).toBeNull();
    expect(within(viewGroup).getByTestId("dock-minimap")).toBeTruthy();

    const tourBtn = screen.getByTestId("dock-tour-guide");
    const tourWrapper = tourBtn.closest(".p2a-dock-item");
    const settingsWrapper = screen.getByTestId("tour-target-settings");
    expect(tourWrapper?.getAttribute("data-tooltip")).toBe("Tour Guide");
    expect(tourWrapper?.nextElementSibling).toBe(settingsWrapper);

    fireEvent.click(screen.getByTestId("dock-tools"));
    const toolsMenu = await screen.findByTestId("tools-menu");
    const mcpBtn = within(toolsMenu).getByTestId("settings-mcp-token-btn");

    expect(within(toolsMenu).queryByTestId("dock-tour-guide")).toBeNull();
    expect(within(toolsMenu).queryByTestId("dock-inspector")).toBeNull();
    expect(mcpBtn.textContent).toContain("MCP HTTP Endpoint & Token");

    fireEvent.click(tourBtn);
    expect(onStartTour).toHaveBeenCalledTimes(1);
    expect(screen.queryByTestId("tools-menu")).toBeNull();
  });

  it("shows MCP Approval Inbox pending badge on Setting button and opens inbox from tools-menu", async () => {
    const onOpenMcpInbox = vi.fn();
    render(
      <CanvasToolDock
        leftPanel={null}
        showMiniMap={false}
        hasSelection={false}
        hasActiveDoc={true}
        canUndo={false}
        canRedo={false}
        busy={false}
        mcpPendingCount={2}
        onToggleLeftPanel={vi.fn()}
        onAddAnnotation={vi.fn()}
        onUndo={vi.fn()}
        onRedo={vi.fn()}
        onDeleteSelected={vi.fn()}
        onAutoLayout={vi.fn()}
        onFitView={vi.fn()}
        onToggleMiniMap={vi.fn()}
        onOpenMcpInbox={onOpenMcpInbox}
      />
    );

    expect(screen.getByTestId("dock-tools-mcp-badge").textContent).toBe("2");
    fireEvent.click(screen.getByTestId("dock-tools"));
    const toolsMenu = await screen.findByTestId("tools-menu");
    const inboxBtn = within(toolsMenu).getByTestId("mcp-inbox-button");
    expect(inboxBtn.getAttribute("aria-label")).toBe("MCP Approval Inbox (2 pending)");
    expect(inboxBtn.textContent).toContain("2");

    fireEvent.click(inboxBtn);
    expect(onOpenMcpInbox).toHaveBeenCalledTimes(1);
    expect(screen.queryByTestId("tools-menu")).toBeNull();
  });

  it("renders the Laser Pointer button directly above the trash button in dock-edit-group with tooltip and toggle state", () => {
    const onToggleLaser = vi.fn();
    const { rerender } = render(
      <CanvasToolDock
        leftPanel={null}
        showMiniMap={false}
        hasSelection={true}
        hasActiveDoc={true}
        canUndo={true}
        canRedo={false}
        busy={false}
        laserActive={false}
        onToggleLaser={onToggleLaser}
        onToggleLeftPanel={vi.fn()}
        onAddAnnotation={vi.fn()}
        onUndo={vi.fn()}
        onRedo={vi.fn()}
        onDeleteSelected={vi.fn()}
        onAutoLayout={vi.fn()}
        onFitView={vi.fn()}
        onToggleMiniMap={vi.fn()}
      />
    );

    const editGroup = screen.getByTestId("dock-edit-group");
    const laserBtn = within(editGroup).getByTestId("dock-laser");
    const deleteBtn = within(editGroup).getByTestId("dock-delete");
    const laserItem = laserBtn.closest(".p2a-dock-item");
    expect(laserBtn.closest(".p2a-dock-item")?.getAttribute("data-tooltip")).toBe("Laser Pointer (L)");
    expect(laserBtn.getAttribute("aria-pressed")).toBe("false");
    const laserWrapper = laserBtn.closest(".p2a-dock-item") as Element | null;
    const deleteWrapper = deleteBtn.closest(".p2a-dock-item") as Element | null;
    expect(laserWrapper).toBeTruthy();
    expect(deleteWrapper).toBeTruthy();
    expect((laserWrapper as Element).nextElementSibling).toBe(deleteWrapper);
    expect(laserItem?.getAttribute("data-tooltip")).toBe("Laser Pointer (L)");

    fireEvent.click(laserBtn);
    expect(onToggleLaser).toHaveBeenCalledTimes(1);

    rerender(
      <CanvasToolDock
        leftPanel={null}
        showMiniMap={false}
        hasSelection={true}
        hasActiveDoc={true}
        canUndo={true}
        canRedo={false}
        busy={false}
        laserActive={true}
        onToggleLaser={onToggleLaser}
        onToggleLeftPanel={vi.fn()}
        onAddAnnotation={vi.fn()}
        onUndo={vi.fn()}
        onRedo={vi.fn()}
        onDeleteSelected={vi.fn()}
        onAutoLayout={vi.fn()}
        onFitView={vi.fn()}
        onToggleMiniMap={vi.fn()}
      />
    );
    const liveLaserBtn = screen.getByTestId("dock-laser");
    expect(liveLaserBtn.getAttribute("aria-pressed")).toBe("true");
    expect(liveLaserBtn.closest(".p2a-dock-item")?.getAttribute("data-tooltip")).toBe("Laser Pointer: ON (L / Esc)");
  });

  it("places Import from AWS inside panel-menu with pressed state on Panels button and click dispatch", async () => {
    const onOpenAwsImport = vi.fn();
    const { rerender } = render(
      <CanvasToolDock
        leftPanel={null}
        showMiniMap={false}
        hasSelection={false}
        hasActiveDoc={true}
        canUndo={false}
        canRedo={false}
        busy={false}
        awsImportOpen={false}
        onOpenAwsImport={onOpenAwsImport}
        onToggleLeftPanel={vi.fn()}
        onAddAnnotation={vi.fn()}
        onUndo={vi.fn()}
        onRedo={vi.fn()}
        onDeleteSelected={vi.fn()}
        onAutoLayout={vi.fn()}
        onFitView={vi.fn()}
        onToggleMiniMap={vi.fn()}
      />
    );
    const panelBtn = screen.getByTestId("dock-panel");
    expect(panelBtn.getAttribute("aria-pressed")).toBe("false");
    fireEvent.click(panelBtn);
    const btn = await screen.findByTestId("dock-aws-import");
    expect(btn.getAttribute("aria-current")).toBeNull();
    fireEvent.click(btn);
    expect(onOpenAwsImport).toHaveBeenCalledTimes(1);
    expect(screen.queryByTestId("panel-menu")).toBeNull();

    rerender(
      <CanvasToolDock
        leftPanel={null}
        showMiniMap={false}
        hasSelection={false}
        hasActiveDoc={true}
        canUndo={false}
        canRedo={false}
        busy={false}
        awsImportOpen={true}
        onOpenAwsImport={onOpenAwsImport}
        onToggleLeftPanel={vi.fn()}
        onAddAnnotation={vi.fn()}
        onUndo={vi.fn()}
        onRedo={vi.fn()}
        onDeleteSelected={vi.fn()}
        onAutoLayout={vi.fn()}
        onFitView={vi.fn()}
        onToggleMiniMap={vi.fn()}
      />
    );
    expect(screen.getByTestId("dock-panel").getAttribute("aria-pressed")).toBe("true");
    fireEvent.click(screen.getByTestId("dock-panel"));
    expect((await screen.findByTestId("dock-aws-import")).getAttribute("aria-current")).toBe("true");
  });

  it("auto-reveals panel-menu, annotation accordion, and tools-menu when controlled by tourReveal", async () => {
    const baseProps = {
      leftPanel: null,
      showMiniMap: false,
      hasSelection: false,
      hasActiveDoc: true,
      canUndo: false,
      canRedo: false,
      busy: false,
      theme: "system" as const,
      onThemeChange: vi.fn(),
      onToggleLeftPanel: vi.fn(),
      onAddAnnotation: vi.fn(),
      onOpenAwsImport: vi.fn(),
      onOpenMcpInbox: vi.fn(),
      onOpenMcpToken: vi.fn(),
      onUndo: vi.fn(),
      onRedo: vi.fn(),
      onDeleteSelected: vi.fn(),
      onAutoLayout: vi.fn(),
      onFitView: vi.fn(),
      onToggleMiniMap: vi.fn()
    };
    const { rerender } = render(<CanvasToolDock {...baseProps} tourReveal="dock-panels-annotations" />);
    expect(await screen.findByTestId("panel-menu")).toBeTruthy();
    expect(screen.getByTestId("panel-menu-browse")).toBeTruthy();
    expect(screen.getByTestId("panel-menu-annotations")).toBeTruthy();
    expect(screen.getByTestId("annotation-add-menu")).toBeTruthy();

    rerender(<CanvasToolDock {...baseProps} tourReveal="dock-tools" />);
    expect(screen.queryByTestId("panel-menu")).toBeNull();
    const toolsMenu = await screen.findByTestId("tools-menu");
    expect(within(toolsMenu).getByTestId("tools-menu-layout")).toBeTruthy();
    expect(within(toolsMenu).getByTestId("tools-menu-mcp-theme")).toBeTruthy();

    rerender(<CanvasToolDock {...baseProps} tourReveal={null} />);
    expect(screen.queryByTestId("panel-menu")).toBeNull();
    expect(screen.queryByTestId("tools-menu")).toBeNull();
  });

  it("renders Realtime Collaboration button above Tour Guide/Setting with live dot and popover slot", () => {
    const onToggleCollab = vi.fn();
    const baseProps = {
      leftPanel: null,
      showMiniMap: false,
      hasSelection: false,
      hasActiveDoc: true,
      canUndo: false,
      canRedo: false,
      busy: false,
      onToggleLeftPanel: vi.fn(),
      onAddAnnotation: vi.fn(),
      onStartTour: vi.fn(),
      onToggleCollab,
      onUndo: vi.fn(),
      onRedo: vi.fn(),
      onDeleteSelected: vi.fn(),
      onAutoLayout: vi.fn(),
      onFitView: vi.fn(),
      onToggleMiniMap: vi.fn()
    };
    const { rerender } = render(
      <CanvasToolDock {...baseProps} collabOpen={false} collabConnected={false} />
    );
    const collabBtn = screen.getByTestId("dock-collab");
    expect(collabBtn.closest(".p2a-dock-item")?.getAttribute("data-tooltip")).toBe("Realtime Collaboration");
    expect(screen.queryByTestId("dock-collab-live-dot")).toBeNull();
    fireEvent.click(collabBtn);
    expect(onToggleCollab).toHaveBeenCalledTimes(1);

    const collabWrap = collabBtn.closest(".relative");
    const tourWrap = screen.getByTestId("dock-tour-guide").closest(".p2a-dock-item");
    expect(collabWrap?.nextElementSibling).toBe(tourWrap);

    rerender(
      <CanvasToolDock
        {...baseProps}
        collabOpen={true}
        collabConnected={true}
        collabPopover={<div data-testid="mock-collab-popover">Collab</div>}
      />
    );
    expect(screen.getByTestId("dock-collab-live-dot")).toBeTruthy();
    expect(screen.getByTestId("mock-collab-popover")).toBeTruthy();
  });
});
