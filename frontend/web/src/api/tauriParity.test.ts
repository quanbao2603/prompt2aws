// @ts-expect-error Node built-in available in Vitest runner without @types/node in frontend tsconfig
import fs from "node:fs";
// @ts-expect-error Node built-in available in Vitest runner without @types/node in frontend tsconfig
import path from "node:path";
import { afterEach, describe, expect, it, vi } from "vitest";

import { ApiClientError, LocalCanvasApiClient } from "./client";
import { TauriTransport } from "./tauriTransport";
import type { ArchitectureDocument } from "./types";

const SAMPLE_DOC: ArchitectureDocument = {
  schema_version: 2,
  document_revision: 1,
  meta: { id: "doc_parity", title: "Parity Test Doc" },
  pages: [
    {
      id: "page_main",
      name: "Main",
      topology: { containers: [], nodes: [], edges: [] }
    }
  ]
};

function okEnvelope(data: unknown) {
  return {
    ipc_version: "v1",
    ok: true,
    network_state: "local-only",
    data
  };
}

function frontendCwd(): string {
  return (globalThis as { process?: { cwd: () => string } }).process?.cwd() ?? ".";
}

function readRegisteredTauriCommands(): Set<string> {
  const mainRsPath: string = path.resolve(
    frontendCwd(),
    "../../apps/prompt2aws-desktop/src-tauri/src/main.rs"
  );
  const src: string = fs.readFileSync(mainRsPath, "utf8");
  const match = src.match(/tauri::generate_handler!\[([\s\S]*?)\]/);
  if (!match) {
    throw new Error(`Could not locate tauri::generate_handler![...] in ${mainRsPath}`);
  }
  const cmds = match[1]
    .split(",")
    .map((s: string) => s.trim())
    .filter((s: string) => s.length > 0 && !s.startsWith("//"));
  return new Set(cmds);
}

function readDispatchedTauriCommands(): Set<string> {
  const apiDir: string = path.resolve(frontendCwd(), "src/api");
  const files = ["tauriTransport.ts", "tauriRouteHandlers.ts"];
  const cmds = new Set<string>();
  for (const f of files) {
    const src: string = fs.readFileSync(path.join(apiDir, f), "utf8");
    for (const m of src.matchAll(/\b(?:inv|invokeCmd)(?:<[^>]+>)?\(\s*"([^"]+)"/g)) {
      cmds.add(m[1]);
    }
  }
  return cmds;
}

afterEach(() => {
  delete (window as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__;
  vi.useRealTimers();
  vi.restoreAllMocks();
});

describe("Desktop / Tauri Parity & Contract Verification (ADR-018, F-R17-09)", () => {
  it("registers every invoked Tauri command in src-tauri/src/main.rs generate_handler!", () => {
    const registered = readRegisteredTauriCommands();
    const dispatched = readDispatchedTauriCommands();

    expect(dispatched.size).toBeGreaterThanOrEqual(40);
    for (const cmd of dispatched) {
      expect(
        registered.has(cmd),
        `Frontend TauriTransport dispatches '${cmd}', which is missing from src-tauri/src/main.rs`
      ).toBe(true);
    }
  });

  it("maps every route across all 6 frontend API modules to a registered Tauri command or typed 501 DESKTOP_IPC_UNSUPPORTED", async () => {
    const registered = readRegisteredTauriCommands();
    const invokedCmds: Array<{ cmd: string; args?: Record<string, unknown> }> = [];

    const invokeMock = vi.fn(async (cmd: string, args?: Record<string, unknown>) => {
      invokedCmds.push({ cmd, args });
      if (!registered.has(cmd)) {
        throw new Error(`Unregistered Tauri command invoked: ${cmd}`);
      }
      switch (cmd) {
        case "cmd_list_documents":
          return okEnvelope({ documents: [] });
        case "cmd_get_document":
          return okEnvelope({ document: SAMPLE_DOC });
        case "cmd_get_catalog_icon":
          return okEnvelope({ svg: "<svg xmlns='http://www.w3.org/2000/svg'/>" });
        case "cmd_list_chat_messages":
          return okEnvelope({ document_id: "doc_parity", messages: [] });
        case "cmd_list_session_models":
          return okEnvelope({ models: [] });
        case "cmd_list_workspace_iac_files":
          return okEnvelope({ api_version: "v1", files: [] });
        case "cmd_estimate_pricing":
          return okEnvelope({ pricing: { total_monthly_usd_est: 0 } });
        case "cmd_simulate":
          return okEnvelope({ simulation: { run_id: "r1" }, provenance: {} });
        case "cmd_generate_terraform":
          return okEnvelope({ bundle: { files: {}, provenance: {} } });
        case "cmd_preview_autofix":
          return okEnvelope({
            proposal_id: "p_af",
            auto_fix: { requires_approval: true, patch: { target_page_id: "page_main", operations: [] } }
          });
        case "cmd_list_versions":
          return okEnvelope({
            versions: [],
            history_cursor: { current_version_id: null, can_undo: false, can_redo: false, redo_count: 0 }
          });
        default:
          return okEnvelope({ api_version: "v1", ok: true });
      }
    });

    (window as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__ = {
      invoke: invokeMock
    };

    const client = new LocalCanvasApiClient();

    // 1. documentReadApi
    await client.getHealth();
    await client.listDocuments();
    await client.getDocument("doc_parity");
    await client.resetSample("doc_parity");
    await client.getLayout("doc_parity", "page_2");
    await client.listVersions("doc_parity");

    // 2. documentWriteApi (supported)
    await client.saveDocument(SAMPLE_DOC, 1, "save");
    await client.createFromSample("ha_three_tier");
    await client.saveCopy("doc_parity", "Copy");
    await client.requestDeleteApproval("doc_parity", 1);
    await client.deleteDocument("doc_parity", 1, null);
    await client.importYaml("schema_version: 1\n");
    await client.importDrawio("<mxfile/>");
    await client.addPage("doc_parity", 1, "DR", "TB");
    await client.renamePage("doc_parity", "page_2", 2, "DR Region");
    await client.deletePage("doc_parity", "page_2", 3, true);
    await client.applyLayoutPatch("doc_parity", {
      expected_document_revision: 1,
      patch: {
        patch_kind: "layout",
        patch_version: 1,
        target_page_id: "page_main",
        base_full_fingerprint: "sha256:f1",
        source: { actor: "canvas", request_id: "r1" },
        operations: []
      }
    });
    await client.applyTopologyPatch("doc_parity", {
      expected_document_revision: 1,
      patch: {
        patch_kind: "topology",
        patch_version: 1,
        target_page_id: "page_main",
        base_topology_fingerprint: "sha256:t1",
        summary: "op",
        source: { actor: "canvas", request_id: "r2" },
        operations: []
      }
    });
    await client.addElementAtomic("doc_parity", {
      expected_document_revision: 1,
      element_type: "node",
      slug: "amazon-s3"
    });
    await client.moveNodeParentAtomic("doc_parity", {
      expected_document_revision: 1,
      page_id: "page_main",
      node_id: "n1",
      new_parent_id: null
    });
    await client.autoLayoutAtomic("doc_parity", { expected_document_revision: 1 });
    await client.duplicateElementsAtomic("doc_parity", {
      expected_document_revision: 1,
      selected_node_ids: ["n1"]
    });
    await client.getVersionDiff("doc_parity", "v1");
    await client.restoreVersion("doc_parity", "v1", 1);
    await client.undoDocument("doc_parity", 2);
    await client.redoDocument("doc_parity", 3);
    await client.exportArtifact("doc_parity", "svg", { pageId: "page_main" });

    // 3. catalogApi
    await client.searchCatalog("lambda", 10);
    await client.getCatalogMetadata();
    await client.syncCatalog();
    await client.fetchIconDataUrl("icons/lambda.svg");

    // 4. aiApi (supported)
    await client.proposeAiEdit("doc_parity", "Add SQS");
    await client.generateAiArchitecture("Build VPC");
    await client.commitAiProposal("doc_parity", {
      proposal_id: "prop_1",
      document_id: "doc_parity",
      status: "ready_for_approval",
      rounds_used: 1,
      requires_approval: true,
      committed: false,
      provenance: {
        document_id: "doc_parity",
        base_document_revision: 1,
        base_topology_fingerprint: "sha256:t1",
        provider_id: "mock",
        model_id: "mock-v1"
      }
    });
    await client.listSessionModels();
    await client.saveSessionModel({
      provider_preset: "OpenAI",
      protocol: "openai",
      model_id: "gpt-4o"
    });
    await client.deleteSessionModel("m1");
    await client.getSessionByokStatus();
    await client.setSessionByok("openai", "sk-test");
    await client.deleteSessionByok("openai");
    await client.listChatMessages("doc_parity", 20);
    await client.clearChatMessages("doc_parity");

    // 5. workbenchApi (supported)
    await client.getIacBundle("doc_parity", "terraform");
    await client.getPricingReport("doc_parity");
    await client.runSimulation("doc_parity", { seed: 7, initial_requests: 100, max_events: 500 });
    await client.listMcpProposals(null);
    await client.listMcpProposals("doc_parity");
    await client.previewMcpProposal(null, "prop_ws");
    await client.previewMcpProposal("doc_parity", "prop_doc");
    await client.decideMcpProposal(null, "prop_ws", { decision: "reject" });
    await client.decideMcpProposal("doc_parity", "prop_doc", { decision: "reject" });

    // 6. governanceApi (supported)
    await client.getReview("doc_parity", { budget: 100, strict: true });
    await client.previewFindingAutofix("doc_parity", "f1");
    await client.validateIac("doc_parity");
    await client.compareDrift("doc_parity", {
      source_kind: "terraform",
      content: 'resource "aws_s3_bucket" "b" {}'
    });
    await client.listWorkspaceIacFiles();
    await client.compareDriftPath("doc_parity", {
      rel_path: "infra/main.tf",
      source_kind: "terraform"
    });
    await client.applyDriftSync("doc_parity", {
      direction: "iac_to_diagram",
      proposal_id: "prop_drift",
      expected_document_revision: 1,
      base_topology_fingerprint: "sha256:t1",
      approval_token: {}
    });
    await client.importIacPreview({
      source_kind: "terraform",
      content: 'resource "aws_s3_bucket" "b" {}'
    });

    // Replace preview/commit endpoints via TauriTransport
    const transport = new TauriTransport();
    await transport.requestJson("/api/v1/documents/replace-preview", {
      method: "POST",
      body: JSON.stringify({ expected_document_revision: 1, document: SAMPLE_DOC, issue_approval_token: true })
    });
    await transport.requestJson("/api/v1/documents/doc_parity/replace-commit", {
      method: "POST",
      body: JSON.stringify({ expected_document_revision: 1, document: SAMPLE_DOC, approve_destructive: true })
    });

    // Verify specific parameter forwarding for newly added parity routes
    expect(invokeMock).toHaveBeenCalledWith("cmd_layout_document", {
      documentId: "doc_parity",
      pageId: "page_2"
    });
    expect(invokeMock).toHaveBeenCalledWith("cmd_add_page", {
      documentId: "doc_parity",
      expectedDocumentRevision: 1,
      name: "DR",
      direction: "TB"
    });
    expect(invokeMock).toHaveBeenCalledWith("cmd_rename_page", {
      documentId: "doc_parity",
      pageId: "page_2",
      expectedDocumentRevision: 2,
      name: "DR Region"
    });
    expect(invokeMock).toHaveBeenCalledWith("cmd_delete_page", {
      documentId: "doc_parity",
      pageId: "page_2",
      expectedDocumentRevision: 3,
      approveDestructive: true,
      approved: true,
      approvalToken: null
    });
    expect(invokeMock).toHaveBeenCalledWith("cmd_move_node_parent_atomic", {
      documentId: "doc_parity",
      request: expect.objectContaining({ node_id: "n1", new_parent_id: null })
    });
    expect(invokeMock).toHaveBeenCalledWith("cmd_list_workspace_iac_files", {});
    expect(invokeMock).toHaveBeenCalledWith("cmd_compare_drift_path", {
      documentId: "doc_parity",
      relPath: "infra/main.tf",
      sourceKind: "terraform",
      policy: null
    });
    expect(invokeMock).toHaveBeenCalledWith("cmd_apply_drift_sync", {
      documentId: "doc_parity",
      request: expect.objectContaining({ direction: "iac_to_diagram", proposal_id: "prop_drift" })
    });

    // Every intentionally unsupported desktop capability MUST reject with 501 DESKTOP_IPC_UNSUPPORTED (zero 404)
    const unsupportedCalls: Array<() => Promise<unknown>> = [
      () => client.exportBundle("doc_parity", { format: "svg_zip" }),
      () => client.testSessionModel({ protocol: "mock" }),
      () => client.askAiQuestion("doc_parity", "Why ALB?"),
      () => client.estimatePricingWhatIf("doc_parity", { overrides: {} }),
      () => client.getDiscoveryTargets(),
      () => client.runDiscoveryPreview({ target: "mock" }),
      () =>
        transport.requestJson("/api/v1/session/byok/test", {
          method: "POST",
          body: JSON.stringify({ provider: "openai" })
        })
    ];
    for (const fn of unsupportedCalls) {
      await expect(fn()).rejects.toMatchObject({
        status: 501,
        code: "DESKTOP_IPC_UNSUPPORTED"
      } satisfies Partial<ApiClientError>);
    }

    expect(invokedCmds.length).toBeGreaterThan(45);
    for (const call of invokedCmds) {
      expect(registered.has(call.cmd)).toBe(true);
    }
  });

  it("polls workspace MCP proposals in TauriTransport.subscribeEvents, survives transient errors, and cleans up on unsubscribe", async () => {
    vi.useFakeTimers();

    let pollStep = 0;
    const invokeMock = vi.fn(async (cmd: string) => {
      expect(cmd).toBe("cmd_list_workspace_mcp_proposals");
      pollStep += 1;
      if (pollStep === 1) {
        return okEnvelope({
          proposals: [{ proposal_id: "p1", status: "pending_approval", state_revision: 0 }]
        });
      }
      if (pollStep === 2) {
        return okEnvelope({
          proposals: [{ proposal_id: "p1", status: "pending_approval", state_revision: 0 }]
        });
      }
      if (pollStep === 3) {
        throw new Error("transient IPC hiccup");
      }
      return okEnvelope({
        proposals: [
          { proposal_id: "p1", status: "pending_approval", state_revision: 0 },
          { proposal_id: "p2", status: "pending_approval", state_revision: 0 }
        ]
      });
    });

    (window as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__ = {
      invoke: invokeMock
    };

    const transport = new TauriTransport();
    const statuses: boolean[] = [];
    const events: string[] = [];

    const unsubscribe = transport.subscribeEvents(
      (env) => {
        events.push(env.event);
      },
      {
        onStatusChange: (connected) => {
          statuses.push(connected);
        }
      }
    );

    expect(statuses).toEqual([true]);

    // Poll 1: proposal p1 appears -> emits mcp_proposals_changed
    await vi.advanceTimersByTimeAsync(4_000);
    expect(events).toEqual(["mcp_proposals_changed"]);

    // Poll 2: unchanged -> no duplicate event
    await vi.advanceTimersByTimeAsync(4_000);
    expect(events).toEqual(["mcp_proposals_changed"]);

    // Poll 3: transient error -> swallowed, does not crash or flip connected status
    await vi.advanceTimersByTimeAsync(4_000);
    expect(statuses).toEqual([true]);

    // Poll 4: p2 added -> emits mcp_proposals_changed again
    await vi.advanceTimersByTimeAsync(4_000);
    expect(events).toEqual(["mcp_proposals_changed", "mcp_proposals_changed"]);

    // Unsubscribe clears interval and emits status=false
    unsubscribe();
    expect(statuses).toEqual([true, false]);

    const callsAfterUnsub = invokeMock.mock.calls.length;
    await vi.advanceTimersByTimeAsync(12_000);
    expect(invokeMock.mock.calls.length).toBe(callsAfterUnsub);
  });
});
