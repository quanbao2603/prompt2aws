import { afterEach, describe, expect, it, vi } from "vitest";

import { ApiClientError, isTauriRuntime, LocalCanvasApiClient } from "./client";
import { TauriTransport } from "./tauriTransport";
import type { ArchitectureDocument } from "./types";

const SAMPLE_DOC: ArchitectureDocument = {
  schema_version: 2,
  document_revision: 1,
  meta: { id: "doc_desktop", title: "Desktop Architecture" },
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

afterEach(() => {
  delete (window as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__;
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

describe("TauriTransport & lazy LocalCanvasApiClient desktop IPC", () => {
  it("detects Tauri runtime only when window.__TAURI_INTERNALS__.invoke is present", () => {
    expect(isTauriRuntime()).toBe(false);
    (window as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__ = {
      invoke: vi.fn()
    };
    expect(isTauriRuntime()).toBe(true);
  });

  it("dispatches document CRUD, catalog icon caching, autofix preview, chat history, and export via __TAURI_INTERNALS__.invoke", async () => {
    const fetchSpy = vi.fn();
    vi.stubGlobal("fetch", fetchSpy);

    const invokeMock = vi.fn(async (cmd: string, _args?: Record<string, unknown>) => {
      switch (cmd) {
        case "cmd_list_documents":
          return okEnvelope({
            documents: [
              {
                id: "doc_desktop",
                title: "Desktop Architecture",
                document_revision: 1,
                topology_fingerprint: "sha256:t1",
                full_fingerprint: "sha256:f1"
              }
            ]
          });
        case "cmd_get_document":
          return okEnvelope({ document: SAMPLE_DOC });
        case "cmd_save_document":
          return okEnvelope({
            document: {
              id: "doc_desktop",
              title: "Desktop Architecture",
              document_revision: 2,
              topology_fingerprint: "sha256:t2",
              full_fingerprint: "sha256:f2"
            },
            version: {
              version_id: "v2",
              document_revision: 2,
              actor: "web-user",
              summary: "Saved",
              created_at_epoch_secs: 1700000000
            }
          });
        case "cmd_get_catalog_icon":
          return okEnvelope("<svg xmlns='http://www.w3.org/2000/svg'/>");
        case "cmd_preview_autofix":
          return okEnvelope({
            api_version: "v1",
            proposal_id: "prop_af_1",
            document_id: "doc_desktop",
            document_revision: 1,
            auto_fix: {
              finding_id: "f_tls",
              rule_id: "SEC-TLS-MISSING-001",
              patch: {
                target_page_id: "page_main",
                base_topology_fingerprint: "sha256:t1",
                summary: "Enable TLS",
                operations: []
              },
              summary: "Enable TLS",
              rationale: "Encrypt in transit",
              requires_approval: true
            },
            proposed_document: SAMPLE_DOC,
            guardrail_preview: {
              committed: false,
              proposed_review: {},
              cost_delta: {
                before_estimate: {},
                proposed_estimate: {},
                delta_monthly_usd: 0,
                percentage_delta: 0,
                assumptions_changed: []
              },
              iac_proposal: {}
            },
            after_layout: { validation: { issues: [] }, layouts: [] },
            edit_gate_fingerprint: "sha256:t1",
            committed: false
          });
        case "cmd_list_chat_messages":
          return okEnvelope({
            api_version: "v1",
            document_id: "doc_desktop",
            messages: [
              {
                message_id: "msg_1",
                document_id: "doc_desktop",
                role: "user",
                content_redacted: "Add WAF [REDACTED_SECRET]",
                proposal_id: "prop_1",
                model_id: "mock-v1",
                created_at: 1700000100
              }
            ]
          });
        case "cmd_clear_chat_messages":
          return okEnvelope({ api_version: "v1", document_id: "doc_desktop", cleared: 1 });
        case "cmd_export_artifact":
          return okEnvelope({
            api_version: "v1",
            format: "svg",
            mime_type: "image/svg+xml",
            fidelity: "exact",
            warnings: [],
            content: { encoding: "utf-8", data: "<svg/>" }
          });
        case "cmd_generate_terraform":
          return okEnvelope({
            api_version: "v1",
            bundle: {
              provenance: {},
              files: { "template.yaml": "AWSTemplateFormatVersion: '2010-09-09'\n" },
              mapped_resources: [],
              unmapped_ids: [],
              warnings: [],
              requires_approval: true
            }
          });
        case "cmd_add_element_atomic":
          return okEnvelope({
            api_version: "v1",
            document: SAMPLE_DOC,
            summary: {
              id: "doc_desktop",
              title: "Desktop Architecture",
              document_revision: 3,
              topology_fingerprint: "sha256:t3",
              full_fingerprint: "sha256:f3"
            },
            version: {
              version_id: "v3",
              document_revision: 3,
              actor: "canvas-user",
              summary: "Add element",
              created_at_epoch_secs: 1700000200
            },
            validation: { issues: [] },
            topology_fingerprint: "sha256:t3",
            full_fingerprint: "sha256:f3",
            layouts: [],
            added_id: "n_1",
            added_type: "node",
            added_edge_id: null
          });
        case "cmd_save_session_model":
          return okEnvelope({
            api_version: "v1",
            model: {
              id: "m_1",
              provider_preset: "OpenAI",
              protocol: "openai",
              model_id: "gpt-4o",
              base_url: null,
              has_api_key: true
            },
            models: []
          });
        case "cmd_ai_propose":
          return okEnvelope({
            api_version: "v1",
            proposal_id: "prop_1",
            document_id: "doc_desktop",
            status: "ready_for_approval",
            rounds_used: 1,
            requires_approval: true,
            committed: false,
            provenance: {
              document_id: "doc_desktop",
              base_document_revision: 1,
              base_topology_fingerprint: "sha256:t1",
              provider_id: "mock",
              model_id: "mock-v1"
            }
          });
        default:
          throw new Error(`Unexpected command: ${cmd}`);
      }
    });

    (window as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__ = {
      invoke: invokeMock
    };

    const client = new LocalCanvasApiClient();
    const docs = await client.listDocuments();
    expect(docs).toHaveLength(1);
    expect(docs[0].id).toBe("doc_desktop");

    const doc = await client.getDocument("doc_desktop");
    expect(doc.meta.title).toBe("Desktop Architecture");

    const saved = await client.saveDocument(SAMPLE_DOC, 1, "Save test");
    expect(saved.document.document_revision).toBe(2);

    const [icon1, icon2] = await Promise.all([
      client.fetchIconDataUrl("icons/lambda.svg"),
      client.fetchIconDataUrl("icons/lambda.svg")
    ]);
    expect(icon1).toContain("data:image/svg+xml;charset=utf-8,");
    expect(icon2).toBe(icon1);
    expect(invokeMock.mock.calls.filter(([c]) => c === "cmd_get_catalog_icon")).toHaveLength(1);

    const autofix = await client.previewFindingAutofix("doc_desktop", "f_tls", {
      monthly_budget_usd: 150
    });
    expect(autofix.proposal_id).toBe("prop_af_1");
    expect(autofix.auto_fix.requires_approval).toBe(true);

    const msgs = await client.listChatMessages("doc_desktop", 50);
    expect(msgs).toHaveLength(1);
    expect(msgs[0].content_redacted).toContain("[REDACTED_SECRET]");

    const cleared = await client.clearChatMessages("doc_desktop");
    expect(cleared.cleared).toBe(1);

    const exported = await client.exportArtifact("doc_desktop", "svg", { theme: "light" });
    expect(exported.content.data).toBe("<svg/>");
    expect(invokeMock).toHaveBeenCalledWith(
      "cmd_export_artifact",
      expect.objectContaining({
        documentId: "doc_desktop",
        format: "svg",
        theme: "aws_official"
      })
    );

    const cfn = await client.getIacBundle("doc_desktop", "cloudformation");
    expect(cfn.files["template.yaml"]).toContain("2010-09-09");
    expect(invokeMock).toHaveBeenCalledWith("cmd_generate_terraform", {
      documentId: "doc_desktop",
      format: "cloudformation",
      pageId: null
    });

    await client.addElementAtomic("doc_desktop", {
      expected_document_revision: 2,
      element_type: "node",
      slug: "lambda"
    });
    expect(invokeMock).toHaveBeenCalledWith("cmd_add_element_atomic", {
      documentId: "doc_desktop",
      request: expect.objectContaining({ element_type: "node", slug: "lambda" })
    });

    await client.saveSessionModel({
      provider_preset: "OpenAI",
      protocol: "openai",
      model_id: "gpt-4o",
      api_key: "sk-test"
    });
    expect(invokeMock).toHaveBeenCalledWith("cmd_save_session_model", {
      request: expect.objectContaining({ provider_preset: "OpenAI", model_id: "gpt-4o" })
    });

    await client.proposeAiEdit("doc_desktop", "Add WAF", "mock");
    expect(invokeMock).toHaveBeenCalledWith("cmd_ai_propose", {
      request: expect.objectContaining({
        document_id: "doc_desktop",
        is_generate: false,
        prompt: "Add WAF"
      })
    });

    await expect(
      client.testSessionModel({ protocol: "mock" })
    ).rejects.toMatchObject({ status: 501, code: "DESKTOP_IPC_UNSUPPORTED" });

    expect(fetchSpy).not.toHaveBeenCalled();
  });

  it("maps failed DesktopIpcResponse envelopes to typed ApiClientError", async () => {
    (window as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__ = {
      invoke: vi.fn().mockResolvedValue({
        ipc_version: "v1",
        ok: false,
        network_state: "local-only",
        data: null,
        error_code: "DOC_NOT_FOUND",
        error_message: "document missing"
      })
    };

    const transport = new TauriTransport();
    await expect(transport.requestJson("/api/v1/documents/missing")).rejects.toMatchObject({
      name: "ApiClientError",
      status: 404,
      code: "DOC_NOT_FOUND"
    } satisfies Partial<ApiClientError>);
  });

  it("maps delete-approval, DELETE /documents/:id, and save-copy with optional title (WLP-2)", async () => {
    const token = {
      token_id: "tok_1",
      proposal_id: "delete_doc:doc_desktop:r3",
      action: "delete_document",
      actor: { kind: "web_user" },
      document_id: "doc_desktop",
      expected_revision: 3,
      topology_fingerprint: "sha256:t3",
      expires_at_epoch_secs: 1700000300,
      nonce: "n_1",
      signature: "sig_1"
    };
    const invokeMock = vi.fn(async (cmd: string) => {
      switch (cmd) {
        case "cmd_save_copy":
          return okEnvelope({
            api_version: "v1",
            document: SAMPLE_DOC,
            topology_fingerprint: "sha256:t1",
            full_fingerprint: "sha256:f1",
            summary: {
              id: "doc_desktop_copy",
              title: "Custom Copy Title",
              document_revision: 1,
              topology_fingerprint: "sha256:t1",
              full_fingerprint: "sha256:f1"
            },
            version: {
              version_id: "v1",
              document_revision: 1,
              actor: "web-user",
              summary: "Saved copy",
              created_at_epoch_secs: 1700000000
            },
            validation: { issues: [] },
            layouts: []
          });
        case "cmd_request_delete_approval":
          return okEnvelope({
            api_version: "v1",
            proposal_id: token.proposal_id,
            approval_token: token,
            topology_fingerprint: "sha256:t3",
            expires_at_epoch_secs: 1700000300
          });
        case "cmd_delete_document":
          return okEnvelope({
            api_version: "v1",
            deleted: {
              id: "doc_desktop",
              title: "Desktop Architecture",
              document_revision: 3,
              topology_fingerprint: "sha256:t3",
              full_fingerprint: "sha256:f3"
            }
          });
        default:
          throw new Error(`Unexpected command: ${cmd}`);
      }
    });

    (window as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__ = {
      invoke: invokeMock
    };

    const client = new LocalCanvasApiClient();
    const copy = await client.saveCopy("doc_desktop", "Custom Copy Title");
    expect(copy.summary.id).toBe("doc_desktop_copy");
    expect(invokeMock).toHaveBeenCalledWith("cmd_save_copy", {
      documentId: "doc_desktop",
      title: "Custom Copy Title"
    });

    const approval = await client.requestDeleteApproval("doc_desktop", 3);
    expect(approval.proposal_id).toBe("delete_doc:doc_desktop:r3");
    expect(invokeMock).toHaveBeenCalledWith("cmd_request_delete_approval", {
      documentId: "doc_desktop",
      expectedDocumentRevision: 3
    });

    const deleted = await client.deleteDocument("doc_desktop", 3, approval.approval_token);
    expect(deleted.deleted.id).toBe("doc_desktop");
    expect(invokeMock).toHaveBeenCalledWith("cmd_delete_document", {
      documentId: "doc_desktop",
      expectedDocumentRevision: 3,
      approvalToken: token
    });
  });

  it("maps MCP inbox routes GET /mcp-proposals, GET /mcp-proposals/:pid/preview, POST /mcp-proposals/:pid/decide (WLP-3)", async () => {
    const invokeMock = vi.fn(async (cmd: string) => {
      switch (cmd) {
        case "cmd_list_mcp_proposals":
          return okEnvelope({ api_version: "v1", schema_version: 1, proposals: [] });
        case "cmd_preview_mcp_proposal":
          return okEnvelope({
            api_version: "v1",
            schema_version: 1,
            proposal_id: "prop_1",
            document_id: "doc_desktop",
            base_revision: 1,
            fingerprint: "sha256:t1",
            status: "pending_approval",
            created_at_epoch_secs: 1700000000,
            proposed_document: SAMPLE_DOC,
            page_layouts: [],
            validation: { issues: [] }
          });
        case "cmd_decide_mcp_proposal":
          return okEnvelope({ api_version: "v1", proposal_id: "prop_1", status: "approved_by_human", committed: false });
        default:
          throw new Error(`Unexpected command: ${cmd}`);
      }
    });
    (window as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__ = { invoke: invokeMock };

    const client = new LocalCanvasApiClient();
    const listRes = await client.listMcpProposals("doc_desktop");
    expect(listRes.proposals).toEqual([]);
    expect(invokeMock).toHaveBeenCalledWith("cmd_list_mcp_proposals", { documentId: "doc_desktop" });

    const previewRes = await client.previewMcpProposal("doc_desktop", "prop_1");
    expect(previewRes.proposal_id).toBe("prop_1");
    expect(invokeMock).toHaveBeenCalledWith("cmd_preview_mcp_proposal", {
      documentId: "doc_desktop",
      proposalId: "prop_1"
    });

    const decideRes = await client.decideMcpProposal("doc_desktop", "prop_1", {
      decision: "mark_approved",
      expected_document_revision: 3
    });
    expect(decideRes.status).toBe("approved_by_human");
    expect(invokeMock).toHaveBeenCalledWith("cmd_decide_mcp_proposal", {
      documentId: "doc_desktop",
      proposalId: "prop_1",
      decision: "mark_approved",
      expectedDocumentRevision: 3,
      approvalToken: null
    });
  });

  it("maps POST /import/iac-preview, canonical export formats, and returns 501 DESKTOP_IPC_UNSUPPORTED for exportBundle (WLP-4)", async () => {
    const invokeMock = vi.fn(async (cmd: string) => {
      switch (cmd) {
        case "cmd_import_iac_preview":
          return okEnvelope({
            api_version: "v1",
            requires_approval: true,
            preview: {
              source_kind: "terraform",
              source_id: "main",
              document: SAMPLE_DOC,
              mapped_count: 1,
              unknown_resources: [],
              warnings: []
            },
            page_layouts: [],
            layout_unavailable_reason: null
          });
        case "cmd_export_artifact":
          return okEnvelope({
            api_version: "v1",
            format: "yaml",
            mime_type: "application/yaml",
            fidelity: "canonical",
            warnings: [],
            content: { encoding: "utf-8", data: "schema_version: 1\n" }
          });
        default:
          throw new Error(`Unexpected command: ${cmd}`);
      }
    });
    (window as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__ = { invoke: invokeMock };

    const client = new LocalCanvasApiClient();
    const previewRes = await client.importIacPreview({
      source_kind: "terraform",
      source_id: "main",
      content: 'resource "aws_vpc" "v" {}'
    });
    expect(previewRes.preview.source_kind).toBe("terraform");
    expect(invokeMock).toHaveBeenCalledWith("cmd_import_iac_preview", {
      sourceKind: "terraform",
      sourceId: "main",
      content: 'resource "aws_vpc" "v" {}'
    });

    const yamlExport = await client.exportArtifact("doc_desktop", "yaml");
    expect(yamlExport.format).toBe("yaml");
    expect(invokeMock).toHaveBeenCalledWith(
      "cmd_export_artifact",
      expect.objectContaining({ documentId: "doc_desktop", format: "yaml" })
    );

    await expect(
      client.exportBundle("doc_desktop", { format: "svg_zip" })
    ).rejects.toMatchObject({
      status: 501,
      code: "DESKTOP_IPC_UNSUPPORTED"
    });
  });

  it("maps GET /versions/:vid/diff to cmd_get_version_diff (WLP-7)", async () => {
    const invokeMock = vi.fn(async (cmd: string) => {
      if (cmd === "cmd_get_version_diff") {
        return okEnvelope({
          api_version: "v1",
          document_id: "doc_desktop",
          live_revision: 3,
          version_id: "ver_2",
          version_revision: 2,
          summary: {
            added_pages: [],
            removed_pages: [],
            updated_pages: ["page_main"],
            added_nodes: 1,
            removed_nodes: 0,
            updated_nodes: 0,
            added_containers: 0,
            removed_containers: 0,
            updated_containers: 0,
            added_edges: 0,
            removed_edges: 0,
            updated_edges: 0,
            layout_only_nodes: 1,
            layout_only_containers: 0,
            layout_only_edges: 0
          },
          pages: [],
          snapshot_document: SAMPLE_DOC,
          page_layouts: [],
          layout_unavailable_reason: null
        });
      }
      throw new Error(`Unexpected command: ${cmd}`);
    });
    (window as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__ = { invoke: invokeMock };

    const client = new LocalCanvasApiClient();
    const diff = await client.getVersionDiff("doc_desktop", "ver_2");
    expect(diff.version_id).toBe("ver_2");
    expect(diff.summary.layout_only_nodes).toBe(1);
    expect(invokeMock).toHaveBeenCalledWith("cmd_get_version_diff", {
      documentId: "doc_desktop",
      versionId: "ver_2"
    });
  });

  it("forwards clear_api_key and maps GET/POST/DELETE /session/byok on TauriTransport (R17-A2)", async () => {
    const invokeMock = vi.fn(async (cmd: string) => {
      switch (cmd) {
        case "cmd_save_session_model":
          return okEnvelope({
            api_version: "v1",
            model: {
              id: "m_1",
              provider_preset: "OpenAI",
              protocol: "openai",
              model_id: "gpt-4o",
              has_api_key: false,
              storage_mode: "keyring"
            },
            models: []
          });
        case "cmd_get_byok_status":
        case "cmd_set_byok_session":
        case "cmd_delete_byok_session":
          return okEnvelope({
            api_version: "v1",
            providers: {
              openai: cmd === "cmd_set_byok_session",
              gemini: false,
              bedrock: false,
              openai_compatible: false,
              anthropic_compatible: false,
              ollama: true,
              mock: true
            },
            openai_compatible_base_url: null,
            storage_mode: "memory",
            session_storage_mode: "memory"
          });
        default:
          throw new Error(`Unexpected command: ${cmd}`);
      }
    });
    (window as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__ = { invoke: invokeMock };

    const client = new LocalCanvasApiClient();
    const clearedModel = await client.saveSessionModel({
      id: "m_1",
      provider_preset: "OpenAI",
      protocol: "openai",
      model_id: "gpt-4o",
      clear_api_key: true
    });
    expect(clearedModel.model.storage_mode).toBe("keyring");
    expect(invokeMock).toHaveBeenCalledWith("cmd_save_session_model", {
      request: expect.objectContaining({
        id: "m_1",
        clear_api_key: true
      })
    });

    await client.getSessionByokStatus();
    expect(invokeMock).toHaveBeenCalledWith("cmd_get_byok_status", {});

    await client.setSessionByok("openai", "sk-desk-ram");
    expect(invokeMock).toHaveBeenCalledWith("cmd_set_byok_session", {
      provider: "openai",
      apiKey: "sk-desk-ram",
      baseUrl: null,
      clearBaseUrl: false
    });

    await client.deleteSessionByok("openai");
    expect(invokeMock).toHaveBeenCalledWith("cmd_delete_byok_session", {
      provider: "openai"
    });

    const transport = new TauriTransport();
    await expect(
      transport.requestJson("/api/v1/session/byok/test", {
        method: "POST",
        body: JSON.stringify({ provider: "openai" })
      })
    ).rejects.toMatchObject({
      status: 501,
      code: "DESKTOP_IPC_UNSUPPORTED"
    });
  });

  it("maps GET /versions history_cursor and POST /undo, POST /redo on TauriTransport (R17-B2)", async () => {
    const invokeMock = vi.fn(async (cmd: string) => {
      switch (cmd) {
        case "cmd_list_versions":
          return okEnvelope({
            api_version: "v1",
            versions: [
              {
                version_id: "v2",
                document_revision: 1,
                parent_version_id: "v1",
                actor: "web-user",
                summary: "v2",
                created_at_epoch_secs: 1700000002
              }
            ],
            history_cursor: {
              current_version_id: "v2",
              can_undo: true,
              can_redo: false,
              redo_count: 0
            }
          });
        case "cmd_undo_document":
          return okEnvelope({
            api_version: "v1",
            document: { ...SAMPLE_DOC, document_revision: 2 },
            summary: {
              id: "doc_desktop",
              title: "Desktop Architecture",
              document_revision: 2,
              topology_fingerprint: "sha256:t1",
              full_fingerprint: "sha256:f1"
            },
            target_version_id: "v1",
            target_version_revision: 0,
            history_cursor: {
              current_version_id: "v1",
              can_undo: false,
              can_redo: true,
              redo_count: 1
            }
          });
        case "cmd_redo_document":
          return okEnvelope({
            api_version: "v1",
            document: { ...SAMPLE_DOC, document_revision: 3 },
            summary: {
              id: "doc_desktop",
              title: "Desktop Architecture",
              document_revision: 3,
              topology_fingerprint: "sha256:t2",
              full_fingerprint: "sha256:f2"
            },
            target_version_id: "v2",
            target_version_revision: 1,
            history_cursor: {
              current_version_id: "v2",
              can_undo: true,
              can_redo: false,
              redo_count: 0
            }
          });
        default:
          throw new Error(`Unexpected command: ${cmd}`);
      }
    });
    (window as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__ = { invoke: invokeMock };

    const client = new LocalCanvasApiClient();
    const vers = await client.listVersions("doc_desktop");
    expect(vers).toHaveLength(1);
    expect(client.getCachedHistoryCursor?.("doc_desktop")).toEqual({
      current_version_id: "v2",
      can_undo: true,
      can_redo: false,
      redo_count: 0
    });

    const undone = await client.undoDocument("doc_desktop", 1);
    expect(undone.target_version_id).toBe("v1");
    expect(undone.history_cursor.can_redo).toBe(true);
    expect(invokeMock).toHaveBeenCalledWith("cmd_undo_document", {
      documentId: "doc_desktop",
      expectedDocumentRevision: 1,
      approvalToken: null
    });

    const redone = await client.redoDocument("doc_desktop", 2);
    expect(redone.target_version_id).toBe("v2");
    expect(redone.history_cursor.can_redo).toBe(false);
    expect(invokeMock).toHaveBeenCalledWith("cmd_redo_document", {
      documentId: "doc_desktop",
      expectedDocumentRevision: 2,
      approvalToken: null
    });
  });
});
