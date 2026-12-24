import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import { DismissibleBanner } from "./DismissibleBanner";
import { WorkspaceBanners } from "./WorkspaceBanners";
import { WorkbenchError } from "../workbench/WorkbenchShared";

afterEach(() => cleanup());

describe("DismissibleBanner & WorkbenchError", () => {
  it("renders notice content and invokes onDismiss when clicking the close button", () => {
    const onDismiss = vi.fn();
    render(
      <DismissibleBanner tone="warning" testId="demo-banner" onDismiss={onDismiss}>
        Sample warning text
      </DismissibleBanner>
    );

    expect(screen.getByTestId("demo-banner").textContent).toContain("Sample warning text");
    fireEvent.click(screen.getByRole("button", { name: "Dismiss notification" }));
    expect(onDismiss).toHaveBeenCalledTimes(1);
  });

  it("renders WorkbenchError with a close button wired to onDismiss", () => {
    const onDismiss = vi.fn();
    render(<WorkbenchError message="Boom failure" onDismiss={onDismiss} />);
    expect(screen.getByText("Boom failure")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Dismiss notification" }));
    expect(onDismiss).toHaveBeenCalledTimes(1);
  });
});

describe("WorkspaceBanners offline notice", () => {
  it("dismisses the browser offline banner without reload and re-arms after reconnecting", () => {
    const baseProps = {
      banner: null,
      onRetry: vi.fn(),
      onDismiss: vi.fn()
    };
    const { rerender } = render(<WorkspaceBanners {...baseProps} browserOffline={true} />);

    expect(screen.getByText(/Browser offline/)).toBeTruthy();
    const closeBtn = screen.getByRole("button", { name: "Dismiss offline notification" });
    fireEvent.click(closeBtn);
    expect(screen.queryByText(/Browser offline/)).toBeNull();

    // Reconnecting resets dismissed state so a future offline event reappears
    rerender(<WorkspaceBanners {...baseProps} browserOffline={false} />);
    rerender(<WorkspaceBanners {...baseProps} browserOffline={true} />);
    expect(screen.getByText(/Browser offline/)).toBeTruthy();
  });
});
