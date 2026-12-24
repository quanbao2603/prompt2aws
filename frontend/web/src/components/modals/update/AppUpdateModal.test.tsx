import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import type { AppUpdateCheckDto } from "../../../api/services/systemUpdateApi";
import { AppUpdateModal } from "./AppUpdateModal";
import { WorkspaceBanners } from "../../shell/WorkspaceBanners";
import { TopToolbar } from "../../toolbar/TopToolbar";

afterEach(() => {
  cleanup();
});

const BASE_STATUS: AppUpdateCheckDto = {
  current_version: "0.1.0",
  latest_version: "v0.2.0",
  update_available: true,
  disabled: false,
  offline: false,
  can_self_update: true,
  rollback_available: false,
  repo: "quanbao2603/prompt2aws",
  target: "x86_64-pc-windows-msvc",
  install_dir: "C:\\Programs\\prompt2aws",
  release_url: "https://github.com/quanbao2603/prompt2aws/releases/tag/v0.2.0",
  release_notes: "Self-update & safe restart",
  published_at: "2026-12-24T00:00:00Z",
  checked_at_epoch_secs: 1700000000,
  status_message: "New version v0.2.0 is available (current: 0.1.0)"
};

describe("AppUpdateModal and update banner (v0.2.0)", () => {
  it("shows up-to-date state without apply or rollback buttons", async () => {
    const upToDate: AppUpdateCheckDto = {
      ...BASE_STATUS,
      latest_version: "v0.1.0",
      update_available: false,
      status_message: "Up to date (0.1.0)"
    };
    render(
      <AppUpdateModal
        open
        initialStatus={upToDate}
        checkUpdate={vi.fn().mockResolvedValue(upToDate)}
        applyUpdate={vi.fn()}
        rollbackUpdate={vi.fn()}
        onClose={vi.fn()}
      />
    );

    expect(await screen.findByTestId("update-current-badge")).toBeTruthy();
    expect(screen.queryByTestId("update-apply-btn")).toBeNull();
    expect(screen.queryByTestId("update-rollback-btn")).toBeNull();
  });

  it("applies update with restart and enters restarting state until server responds", async () => {
    const reloadSpy = vi.fn();
    const applySpy = vi.fn().mockResolvedValue({ status: "restarting", result: { installed_version: "v0.2.0" } });
    render(
      <AppUpdateModal
        open
        initialStatus={BASE_STATUS}
        checkUpdate={vi.fn().mockResolvedValue(BASE_STATUS)}
        applyUpdate={applySpy}
        rollbackUpdate={vi.fn()}
        probeServerReady={vi.fn().mockResolvedValue(true)}
        onReloadPage={reloadSpy}
        onClose={vi.fn()}
      />
    );

    const applyBtn = await screen.findByTestId("update-apply-btn");
    fireEvent.click(applyBtn);
    await waitFor(() => expect(applySpy).toHaveBeenCalledWith({ restart: true }));
    expect(screen.getByTestId("update-restarting-state")).toBeTruthy();
    await waitFor(() => expect(reloadSpy).toHaveBeenCalledTimes(1));
  });

  it("invokes rollback when rollback_available is true", async () => {
    const rollbackSpy = vi.fn().mockResolvedValue({ status: "restarting", result: { restored_binaries: ["prompt2aws.exe"] } });
    const withRollback: AppUpdateCheckDto = { ...BASE_STATUS, rollback_available: true };
    render(
      <AppUpdateModal
        open
        initialStatus={withRollback}
        checkUpdate={vi.fn().mockResolvedValue(withRollback)}
        applyUpdate={vi.fn()}
        rollbackUpdate={rollbackSpy}
        probeServerReady={vi.fn().mockResolvedValue(false)}
        onReloadPage={vi.fn()}
        onClose={vi.fn()}
      />
    );

    fireEvent.click(await screen.findByTestId("update-rollback-btn"));
    await waitFor(() => expect(rollbackSpy).toHaveBeenCalledWith({ restart: true }));
    expect(screen.getByTestId("update-restarting-state")).toBeTruthy();
  });

  it("renders offline and disabled badges when check is unavailable or disabled", async () => {
    const disabledStatus: AppUpdateCheckDto = {
      ...BASE_STATUS,
      update_available: false,
      disabled: true,
      status_message: "Automatic update check disabled via P2A_DISABLE_UPDATE_CHECK"
    };
    const { rerender } = render(
      <AppUpdateModal
        open
        initialStatus={disabledStatus}
        checkUpdate={vi.fn().mockResolvedValue(disabledStatus)}
        applyUpdate={vi.fn()}
        rollbackUpdate={vi.fn()}
        onClose={vi.fn()}
      />
    );
    expect(await screen.findByTestId("update-disabled-badge")).toBeTruthy();

    const offlineStatus: AppUpdateCheckDto = {
      ...BASE_STATUS,
      update_available: false,
      offline: true,
      status_message: "Unable to reach GitHub Releases"
    };
    rerender(
      <AppUpdateModal
        open
        initialStatus={offlineStatus}
        checkUpdate={vi.fn().mockResolvedValue(offlineStatus)}
        applyUpdate={vi.fn()}
        rollbackUpdate={vi.fn()}
        onClose={vi.fn()}
      />
    );
    expect(await screen.findByTestId("update-offline-badge")).toBeTruthy();
  });

  it("renders dismissible update notification banner with Update & Restart button", () => {
    const onOpen = vi.fn();
    const onDismiss = vi.fn();
    render(
      <WorkspaceBanners
        browserOffline={false}
        banner={null}
        availableUpdate={BASE_STATUS}
        onRetry={vi.fn()}
        onDismiss={vi.fn()}
        onOpenUpdateModal={onOpen}
        onDismissUpdate={onDismiss}
      />
    );

    expect(screen.getByTestId("update-available-banner").textContent).toContain("v0.2.0");
    fireEvent.click(screen.getByTestId("update-banner-open-btn"));
    expect(onOpen).toHaveBeenCalledTimes(1);
    fireEvent.click(screen.getByLabelText("Dismiss update notification"));
    expect(onDismiss).toHaveBeenCalledTimes(1);
  });

  it("renders TopToolbar Update button next to Import with pulsing indicator when update is available", () => {
    const onOpenUpdateModal = vi.fn();
    const noop = vi.fn();
    const baseProps = {
      docState: { documents: [], activeDocId: "", revision: 0 },
      uiState: { theme: "dark" as const, activeTab: "canvas" as const },
      docActions: { onSelectDocument: noop, onCreateSample: noop, onTriggerImport: noop },
      exportActions: { onExport: noop },
      navActions: { onThemeChange: noop, onTabChange: noop, onOpenAiModels: noop, onOpenUpdateModal }
    };

    const { rerender } = render(
      <TopToolbar {...baseProps} status={{ busy: false, updateAvailable: false, updateLatestVersion: null }} />
    );
    const idleUpdateBtn = screen.getByTestId("header-update-btn");
    expect(idleUpdateBtn.textContent).toContain("Update");
    expect(screen.queryByTestId("header-update-dot")).toBeNull();
    const importBtn = screen.getByRole("button", { name: /Import/i });
    expect(
      Boolean(idleUpdateBtn.compareDocumentPosition(importBtn) & Node.DOCUMENT_POSITION_FOLLOWING)
    ).toBe(true);

    rerender(
      <TopToolbar {...baseProps} status={{ busy: false, updateAvailable: true, updateLatestVersion: "v0.2.1" }} />
    );
    const alertUpdateBtn = screen.getByTestId("header-update-btn");
    expect(alertUpdateBtn.textContent).toContain("Update v0.2.1");
    expect(screen.getByTestId("header-update-dot")).toBeTruthy();
    fireEvent.click(alertUpdateBtn);
    expect(onOpenUpdateModal).toHaveBeenCalledTimes(1);
  });
});
