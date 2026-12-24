import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import { CollabPopover, type CollabSessionSlice } from "./CollabPopover";

afterEach(() => cleanup());

function makeSession(overrides: Partial<CollabSessionSlice> = {}): CollabSessionSlice {
  return {
    localPeer: { id: "peer_host_1234", name: "Guest 4407", color: "#818cf8" },
    status: "idle",
    role: null,
    inviteCode: "",
    replyCode: "",
    remotePeer: null,
    remoteCursors: [],
    syncState: "idle",
    error: null,
    busy: false,
    updateName: vi.fn(),
    cycleColor: vi.fn(),
    startHosting: vi.fn().mockResolvedValue(undefined),
    completeHostHandshake: vi.fn().mockResolvedValue(undefined),
    startJoining: vi.fn(),
    generateGuestReply: vi.fn().mockResolvedValue(undefined),
    pushCurrentCanvas: vi.fn().mockResolvedValue(undefined),
    disconnect: vi.fn(),
    ...overrides
  };
}

describe("CollabPopover", () => {
  it("renders idle view matching Realtime Collaboration card, supports name edit/color cycle, and starts hosting", () => {
    const storageSpy = { getItem: vi.fn(), setItem: vi.fn(), removeItem: vi.fn() };
    vi.stubGlobal("localStorage", storageSpy);

    const session = makeSession();
    render(<CollabPopover open session={session} onClose={vi.fn()} />);

    expect(screen.getByTestId("collab-popover").textContent).toContain("Realtime Collaboration");
    expect(screen.getByTestId("collab-local-name").textContent).toBe("Guest 4407");

    fireEvent.click(screen.getByTestId("collab-color-btn"));
    expect(session.cycleColor).toHaveBeenCalledTimes(1);

    fireEvent.click(screen.getByTestId("collab-edit-name-btn"));
    fireEvent.change(screen.getByTestId("collab-name-input"), { target: { value: "Alice AWS" } });
    fireEvent.click(screen.getByTestId("collab-name-save"));
    expect(session.updateName).toHaveBeenCalledWith("Alice AWS");

    fireEvent.click(screen.getByTestId("collab-start-btn"));
    expect(session.startHosting).toHaveBeenCalledTimes(1);

    fireEvent.click(screen.getByTestId("collab-join-btn"));
    expect(session.startJoining).toHaveBeenCalledTimes(1);

    expect(storageSpy.getItem).not.toHaveBeenCalled();
    expect(storageSpy.setItem).not.toHaveBeenCalled();
    vi.unstubAllGlobals();
  });

  it("renders hosting flow with invite output, copy button, and reply handshake form", async () => {
    const writeText = vi.fn().mockResolvedValue(undefined);
    vi.stubGlobal("navigator", { ...navigator, clipboard: { writeText } });

    const session = makeSession({
      status: "hosting",
      role: "host",
      inviteCode: "p2a-offer-v1.TESTINVITE"
    });
    render(<CollabPopover open session={session} onClose={vi.fn()} />);

    expect((screen.getByTestId("collab-invite-output") as HTMLTextAreaElement).value).toBe("p2a-offer-v1.TESTINVITE");
    fireEvent.click(screen.getByTestId("collab-copy-invite"));
    expect(writeText).toHaveBeenCalledWith("p2a-offer-v1.TESTINVITE");

    fireEvent.change(screen.getByTestId("collab-reply-input"), { target: { value: "p2a-answer-v1.REPLY" } });
    fireEvent.click(screen.getByTestId("collab-connect-btn"));
    expect(session.completeHostHandshake).toHaveBeenCalledWith("p2a-answer-v1.REPLY");

    fireEvent.click(screen.getByTestId("collab-cancel-btn"));
    expect(session.disconnect).toHaveBeenCalledTimes(1);
    vi.unstubAllGlobals();
  });

  it("renders joining reply generation and connected state with stop/sync actions", () => {
    const sessionJoining = makeSession({
      status: "joining",
      role: "guest",
      replyCode: "p2a-answer-v1.GUESTREPLY"
    });
    const { rerender } = render(<CollabPopover open session={sessionJoining} onClose={vi.fn()} />);

    expect((screen.getByTestId("collab-reply-output") as HTMLTextAreaElement).value).toBe("p2a-answer-v1.GUESTREPLY");
    fireEvent.change(screen.getByTestId("collab-invite-input"), { target: { value: "p2a-offer-v1.OFFER" } });
    fireEvent.click(screen.getByTestId("collab-gen-reply-btn"));
    expect(sessionJoining.generateGuestReply).toHaveBeenCalledWith("p2a-offer-v1.OFFER");

    const sessionConnected = makeSession({
      status: "connected",
      role: "host",
      remotePeer: { id: "peer_b", name: "Guest 8821", color: "#34d399" }
    });
    rerender(<CollabPopover open session={sessionConnected} onClose={vi.fn()} />);
    expect(screen.getByTestId("collab-connected-badge").textContent).toContain("Guest 8821");
    fireEvent.click(screen.getByTestId("collab-sync-btn"));
    expect(sessionConnected.pushCurrentCanvas).toHaveBeenCalledTimes(1);
    fireEvent.click(screen.getByTestId("collab-stop-btn"));
    expect(sessionConnected.disconnect).toHaveBeenCalledTimes(1);
  });
});
