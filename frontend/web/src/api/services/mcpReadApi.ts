/**
 * Lightweight MCP read & token onboarding HTTP API placed in `api-client` chunk
 * so cold-boot proposal/token reads do not pull `workbench-views` (`W-P0-4`, `W-P0-8`).
 */

import { CRUD_TIMEOUT_MS, docUrl, postJson, type JsonTransportPort } from "../transport";
import type { McpProposalListResponseDto } from "../types";

export interface McpTokenStatusDto {
  api_version?: string;
  enabled: boolean;
  protocol_version: string;
  endpoint_url: string | null;
  token: string | null;
  expires_at_epoch_secs: number | null;
  grace_expires_at_epoch_secs: number | null;
  mcp_apps_enabled: boolean;
  token_source: "generated" | "env" | "file" | null;
}

export interface McpReadApiPort {
  listMcpProposals(docId: string | null): Promise<McpProposalListResponseDto>;
  getMcpHttpTokenStatus(): Promise<McpTokenStatusDto>;
  rotateMcpHttpToken(): Promise<McpTokenStatusDto>;
}

export function createMcpReadApi(transport: JsonTransportPort): McpReadApiPort {
  return {
    listMcpProposals(docId) {
      const path = docId ? docUrl(docId, "/mcp-proposals") : "/api/v1/mcp-proposals";
      return transport.requestJson<McpProposalListResponseDto>(path, {
        timeoutMs: CRUD_TIMEOUT_MS
      });
    },

    getMcpHttpTokenStatus() {
      return transport.requestJson<McpTokenStatusDto>("/api/v1/mcp/token", {
        timeoutMs: CRUD_TIMEOUT_MS
      });
    },

    rotateMcpHttpToken() {
      return postJson<McpTokenStatusDto>(transport, "/api/v1/mcp/token/rotate", {}, {
        timeoutMs: CRUD_TIMEOUT_MS
      });
    }
  };
}
