/**
 * Official GitHub Releases self-update API port (`/api/v1/system/update/*`, `v0.2.0`).
 * Kept inside `spec-modal` lazy chunk because update checks/actions are only invoked on demand.
 */

import { CRUD_TIMEOUT_MS, postJson, type JsonTransportPort } from "../transport";

export interface AppUpdateCheckDto {
  current_version: string;
  latest_version: string | null;
  update_available: boolean;
  disabled: boolean;
  offline: boolean;
  can_self_update: boolean;
  rollback_available: boolean;
  repo: string;
  target: string;
  install_dir: string | null;
  release_url: string | null;
  release_notes: string | null;
  published_at: string | null;
  checked_at_epoch_secs: number;
  status_message: string;
}

export interface AppUpdateApplyResult {
  previous_version: string;
  installed_version: string;
  target: string;
  install_dir: string;
  sha256: string;
  updated_binaries: string[];
  rollback_available: boolean;
  restart_recommended: boolean;
}

export interface AppUpdateApplyResponseDto {
  api_version: string;
  status: string;
  restart_requested: boolean;
  result: AppUpdateApplyResult;
}

export interface AppUpdateRollbackResponseDto {
  api_version: string;
  status: string;
  restart_requested: boolean;
  result: {
    restored_binaries: string[];
    install_dir: string;
    restart_recommended: boolean;
  };
}

export interface SystemUpdateApiPort {
  checkAppUpdate(force?: boolean): Promise<AppUpdateCheckDto>;
  applyAppUpdate(opts?: {
    version?: string;
    force?: boolean;
    restart?: boolean;
  }): Promise<AppUpdateApplyResponseDto>;
  rollbackAppUpdate(opts?: { restart?: boolean }): Promise<AppUpdateRollbackResponseDto>;
}

export function createSystemUpdateApi(transport: JsonTransportPort): SystemUpdateApiPort {
  return {
    async checkAppUpdate(force = false) {
      const path = force ? "/api/v1/system/update/check?force=true" : "/api/v1/system/update/check";
      const raw = await transport.requestJson<{ result: AppUpdateCheckDto }>(path, {
        timeoutMs: CRUD_TIMEOUT_MS
      });
      return raw.result;
    },

    applyAppUpdate(opts) {
      const payload = {
        ...(opts?.version ? { version: opts.version } : {}),
        ...(opts?.force !== undefined ? { force: opts.force } : {}),
        ...(opts?.restart !== undefined ? { restart: opts.restart } : {})
      };
      return postJson<AppUpdateApplyResponseDto>(transport, "/api/v1/system/update/apply", payload, {
        timeoutMs: 300_000
      });
    },

    rollbackAppUpdate(opts) {
      const payload = {
        ...(opts?.restart !== undefined ? { restart: opts.restart } : {})
      };
      return postJson<AppUpdateRollbackResponseDto>(
        transport,
        "/api/v1/system/update/rollback",
        payload,
        { timeoutMs: CRUD_TIMEOUT_MS }
      );
    }
  };
}
