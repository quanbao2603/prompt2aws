import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { useToastQueue } from "../../hooks/useToastQueue";
import { ToastStack } from "./ToastStack";

function ToastHarness() {
  const { toasts, pushToast, dismissToast, pauseToast, resumeToast } = useToastQueue();
  return (
    <div>
      <button type="button" onClick={() => pushToast("info", "Info message")}>
        Push Info
      </button>
      <button type="button" onClick={() => pushToast("success", "Saved copy")}>
        Push Success
      </button>
      <button type="button" onClick={() => pushToast("warning", "Check region")}>
        Push Warning
      </button>
      <ToastStack
        toasts={toasts}
        onDismiss={dismissToast}
        onPause={pauseToast}
        onResume={resumeToast}
      />
    </div>
  );
}

describe("ToastStack & useToastQueue (WLP-1)", () => {
  beforeEach(() => {
    vi.useFakeTimers();
  });

  afterEach(() => {
    cleanup();
    vi.useRealTimers();
  });

  it("renders accessible live region and auto-dismisses after 4000ms", () => {
    render(<ToastHarness />);

    const liveRegion = screen.getByRole("status");
    expect(liveRegion.getAttribute("aria-live")).toBe("polite");

    fireEvent.click(screen.getByText("Push Info"));
    const item = screen.getByTestId("toast-item");
    expect(item.getAttribute("data-toast-kind")).toBe("info");
    expect(item.textContent).toContain("Info message");

    act(() => {
      vi.advanceTimersByTime(3999);
    });
    expect(screen.queryByTestId("toast-item")).toBeTruthy();

    act(() => {
      vi.advanceTimersByTime(1);
    });
    expect(screen.queryByTestId("toast-item")).toBeNull();
  });

  it("pauses countdown on mouseEnter and resumes remaining time on mouseLeave", () => {
    render(<ToastHarness />);

    fireEvent.click(screen.getByText("Push Success"));
    const item = screen.getByTestId("toast-item");
    expect(item.getAttribute("data-toast-kind")).toBe("success");

    act(() => {
      vi.advanceTimersByTime(1500);
    });
    fireEvent.mouseEnter(item);

    act(() => {
      vi.advanceTimersByTime(10000);
    });
    expect(screen.getByTestId("toast-item")).toBeTruthy();

    fireEvent.mouseLeave(item);
    act(() => {
      vi.advanceTimersByTime(2499);
    });
    expect(screen.getByTestId("toast-item")).toBeTruthy();

    act(() => {
      vi.advanceTimersByTime(1);
    });
    expect(screen.queryByTestId("toast-item")).toBeNull();
  });

  it("enforces max 3 FIFO toasts by evicting the oldest when pushing a 4th", () => {
    const Harness = () => {
      const { toasts, pushToast, dismissToast, pauseToast, resumeToast } = useToastQueue();
      return (
        <div>
          {[1, 2, 3, 4].map((n) => (
            <button key={n} type="button" onClick={() => pushToast("info", `Toast ${n}`)}>
              Push {n}
            </button>
          ))}
          <ToastStack
            toasts={toasts}
            onDismiss={dismissToast}
            onPause={pauseToast}
            onResume={resumeToast}
          />
        </div>
      );
    };

    render(<Harness />);
    fireEvent.click(screen.getByText("Push 1"));
    fireEvent.click(screen.getByText("Push 2"));
    fireEvent.click(screen.getByText("Push 3"));
    fireEvent.click(screen.getByText("Push 4"));

    const items = screen.getAllByTestId("toast-item");
    expect(items).toHaveLength(3);
    expect(items.map((el) => el.textContent)).toEqual(["Toast 2", "Toast 3", "Toast 4"]);
  });

  it("dismisses toast immediately when clicking Dismiss notification button", () => {
    render(<ToastHarness />);

    fireEvent.click(screen.getByText("Push Warning"));
    expect(screen.getByTestId("toast-item").getAttribute("data-toast-kind")).toBe("warning");

    fireEvent.click(screen.getByLabelText("Dismiss notification"));
    expect(screen.queryByTestId("toast-item")).toBeNull();
  });
});
