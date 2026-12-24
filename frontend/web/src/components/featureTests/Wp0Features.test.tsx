// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, renderHook, screen, waitFor } from "@testing-library/react";

import type { GovernanceApiPort } from "../../api/client";
import type { McpReadApiPort } from "../../api/services/mcpReadApi";
import type { ArchitectureDocument } from "../../api/types";
import { useMcpInbox, type McpInboxApiPort } from "../../hooks/useMcpInbox";
import type { LatestDocSnapshot } from "../../hooks/document/useWorkspaceDocs";
import { AiAssistantDrawer } from "../ai/AiAssistantDrawer";
import { AskAiDrawer } from "../ai/AskAiDrawer";
import { DriftWorkbenchView } from "../governance/drift/DriftView";
import { McpTokenModal } from "../toolbar/McpTokenModal";
import { WorkspaceBanners } from "../shell/WorkspaceBanners";

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

const SAMPLE_DOC: ArchitectureDocument = {
  schema_version: 2,
  document_revision: 1,
  meta: { id: "doc_wp0", title: "W-P0 Test" },
  pages: [{ id: "page_main", name: "Main", topology: { containers: [], nodes: [], edges: [] } }]
};

describe("W-P0 UI features (W-P0-3, W-P0-5, W-P0-7, W-P0-8)", () => {
  it("renders Reload Session button when WorkspaceBanners banner.code is SESSION_EXPIRED (W-P0-3)", () => {
    const onReloadSession = vi.fn();
    const onRetry = vi.fn();
    render(
      <WorkspaceBanners
        browserOffline={false}
        banner={{ kind: "error", code: "SESSION_EXPIRED", text: "Local session expired." }}
        onRetry={onRetry}
        onReloadSession={onReloadSession}
        onDismiss={vi.fn()}
      />
    );
    const btn = screen.getByRole("button", { name: /Reload Session/i });
    fireEvent.click(btn);
    expect(onReloadSession).toHaveBeenCalledTimes(1);
    expect(onRetry).not.toHaveBeenCalled();
  });

  it("confirms format switch over edited DriftView content and disables Diagram -> IaC without target path (W-P0-5)", async () => {
    const confirmSpy = vi.spyOn(window, "confirm").mockReturnValue(false);
    const govApi: GovernanceApiPort = {
      getReview: vi.fn(),
      previewFindingAutofix: vi.fn(),
      validateIac: vi.fn(),
      listWorkspaceIacFiles: vi.fn().mockResolvedValue([]),
      compareDrift: vi.fn().mockResolvedValue({
        proposal_id: "prop_drift_1",
        document_id: "doc_wp0",
        document_revision: 1,
        base_topology_fingerprint: "fp1",
        requires_approval: true,
        approval_token: { proposal_id: "prop_drift_1" },
        comparison: {
          drift: { diagram_topology_fingerprint: "fp1", in_sync_count: 0, items: [], stale_candidates: [] },
          source_to_diagram_proposal: { proposal_id: "prop_drift_1", layout_pins_preserved: true, stale_candidates_preserved: [], topology_patch: {} },
          diagram_to_iac_proposal: { proposal_id: "prop_drift_1", operations: [], presentation_only_skipped: true, proposed_hcl_preview: "# hcl" }
        }
      } as never),
      compareDriftPath: vi.fn(),
      applyDriftSync: vi.fn(),
      previewDriftToDiagram: vi.fn(),
      listWorkspaceWaivers: vi.fn(),
      createWorkspaceWaiver: vi.fn(),
      updateWorkspaceWaiver: vi.fn(),
      deleteWorkspaceWaiver: vi.fn(),
      importIacPreview: vi.fn()
    };

    render(<DriftWorkbenchView api={govApi} docId="doc_wp0" document={SAMPLE_DOC} />);
    const textarea = screen.getByLabelText("External IaC Source Content") as HTMLTextAreaElement;
    fireEvent.change(textarea, { target: { value: 'resource "aws_vpc" "custom" {}' } });
    fireEvent.change(screen.getByLabelText("IaC Source Format"), { target: { value: "cloudformation" } });
    expect(confirmSpy).not.toHaveBeenCalled();
    expect(textarea.value).toContain("custom");
    expect(screen.getByRole("button", { name: "Replace with sample" })).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Keep current" }));
    expect(textarea.value).toContain("custom");

    fireEvent.click(screen.getByRole("button", { name: /Compare Sources/i }));
    fireEvent.click(await screen.findByRole("button", { name: /Diagram -> IaC Proposal/i }));
    const applyBtn = (await screen.findByTestId("drift-apply-sync-btn")) as HTMLButtonElement;
    expect(applyBtn.disabled).toBe(true);
    expect(applyBtn.title).toContain("workspace IaC file");
  });

  it("starts AiAssistantDrawer with empty prompt, removes Architecture Title, clears text+image immediately on submit, and disables ask attach (W-P0-7)", async () => {
    let resolveRun!: (v: boolean) => void;
    const onRunProposal = vi
      .fn()
      .mockImplementationOnce(
        () =>
          new Promise<boolean>((resolve) => {
            resolveRun = resolve;
          })
      )
      .mockResolvedValueOnce(true);
    const makeModelConfig = () => ({
      sessionModels: [
        {
          id: "m_test_mock",
          provider_preset: "Mock",
          protocol: "mock" as const,
          model_id: "mock-v1",
          has_api_key: true,
          storage_mode: "memory" as const
        }
      ],
      selectedModelKey: "profile:m_test_mock",
      onSelectModelKey: vi.fn(),
      onSaveModel: vi.fn(),
      onDeleteModel: vi.fn(),
      onTestModel: vi.fn()
    });
    const makeProposalState = () => ({
      proposal: null,
      onRunProposal,
      onApproveCommit: vi.fn(),
      onDiscardProposal: vi.fn()
    });
    const { rerender } = render(
      <AiAssistantDrawer
        docContext={{ hasActiveDoc: true, busy: false }}
        modeState={{ mode: "generate", onModeChange: vi.fn() }}
        modelConfig={makeModelConfig()}
        proposalState={makeProposalState()}
      />
    );
    expect(screen.queryByLabelText("Architecture Title")).toBeNull();
    const box = screen.getByLabelText("AI Prompt") as HTMLTextAreaElement;
    expect(box.value).toBe("");

    // Attach an image + enter prompt text
    const fileInput = screen.getByTestId("ai-image-input") as HTMLInputElement;
    const pngBytes = new Uint8Array([137, 80, 78, 71, 13, 10, 26, 10]);
    fireEvent.change(fileInput, {
      target: { files: [new File([pngBytes], "arch.png", { type: "image/png" })] }
    });
    await screen.findByTestId("ai-image-meta");
    fireEvent.change(box, { target: { value: "Add SQS queue" } });

    // Submitting clears BOTH prompt text and attached image immediately while request is still pending
    fireEvent.click(screen.getByText("Propose Semantic Patch"));
    await waitFor(() => expect(onRunProposal).toHaveBeenCalledTimes(1));
    await waitFor(() => expect(box.value).toBe(""));
    expect(screen.queryByTestId("ai-image-meta")).toBeNull();

    resolveRun(true);
    await waitFor(() => expect(box.value).toBe(""));

    // Failure also leaves composer clean so user can type next request cleanly
    onRunProposal.mockResolvedValueOnce(false);
    fireEvent.change(box, { target: { value: "Try again" } });
    fireEvent.click(screen.getByText("Propose Semantic Patch"));
    await waitFor(() => expect(onRunProposal).toHaveBeenCalledTimes(2));
    await waitFor(() => expect(box.value).toBe(""));

    // Shift+Enter inserts newline (does not submit); plain Enter submits on AI Architect composer.
    onRunProposal.mockResolvedValueOnce(true);
    fireEvent.change(box, { target: { value: "Add SNS" } });
    fireEvent.keyDown(box, { key: "Enter", shiftKey: true });
    expect(onRunProposal).toHaveBeenCalledTimes(2);
    fireEvent.keyDown(box, { key: "Enter" });
    await waitFor(() => expect(onRunProposal).toHaveBeenCalledTimes(3));
    await waitFor(() => expect(box.value).toBe(""));

    // Ask AI lives in its own dedicated AskAiDrawer (no image upload input, no Read-only Q&A pill).
    const onAskQuestion = vi.fn().mockResolvedValue(true);
    rerender(
      <AskAiDrawer
        hasActiveDoc={true}
        busy={false}
        sessionModels={makeModelConfig().sessionModels}
        selectedModelKey="profile:m_test_mock"
        chatHistory={[]}
        onSelectModelKey={vi.fn()}
        onAskQuestion={onAskQuestion}
        onClearHistory={vi.fn()}
        onClose={vi.fn()}
      />
    );
    expect(screen.queryByLabelText("Upload Diagram Image")).toBeNull();
    expect(screen.queryByText(/Read-only Q&A/i)).toBeNull();
    const askBox = screen.getByLabelText("Ask AI Prompt") as HTMLTextAreaElement;
    fireEvent.change(askBox, { target: { value: "Summarize VPC" } });
    fireEvent.keyDown(askBox, { key: "Enter", shiftKey: true });
    expect(onAskQuestion).not.toHaveBeenCalled();
    fireEvent.keyDown(askBox, { key: "Enter" });
    await waitFor(() => expect(onAskQuestion).toHaveBeenCalledTimes(1));
    await waitFor(() => expect(askBox.value).toBe(""));
  });

  it("fetches and rotates mcp_http_token only on explicit McpTokenModal open/rotate without browser storage (W-P0-8)", async () => {
    const storageSpy = { getItem: vi.fn(), setItem: vi.fn(), removeItem: vi.fn() };
    vi.stubGlobal("localStorage", storageSpy);
    vi.stubGlobal("sessionStorage", storageSpy);

    const mcpApi: Pick<McpReadApiPort, "getMcpHttpTokenStatus" | "rotateMcpHttpToken"> = {
      getMcpHttpTokenStatus: vi.fn().mockResolvedValue({
        enabled: true,
        protocol_version: "2026-07-28",
        endpoint_url: "http://127.0.0.1:47831/mcp",
        token: "a".repeat(64),
        expires_at_epoch_secs: 1800000000,
        grace_expires_at_epoch_secs: null,
        mcp_apps_enabled: true,
        token_source: "env"
      }),
      rotateMcpHttpToken: vi.fn().mockResolvedValue({
        enabled: true,
        protocol_version: "2026-07-28",
        endpoint_url: "http://127.0.0.1:47831/mcp",
        token: "b".repeat(64),
        expires_at_epoch_secs: 1800003600,
        grace_expires_at_epoch_secs: 1800000300,
        mcp_apps_enabled: true,
        token_source: "generated"
      })
    };

    render(<McpTokenModal open={true} api={mcpApi} onClose={vi.fn()} />);
    expect(await screen.findByTestId("mcp-token-enabled-badge")).toBeTruthy();
    expect((screen.getByTestId("mcp-token-value") as HTMLInputElement).value).toBe("a".repeat(64));

    fireEvent.click(screen.getByTestId("mcp-token-rotate-btn"));
    await waitFor(() => {
      expect((screen.getByTestId("mcp-token-value") as HTMLInputElement).value).toBe("b".repeat(64));
    });
    expect(storageSpy.setItem).not.toHaveBeenCalled();
  });

  it("preserves #proposal=<pid> deep-link preview across cold-boot initial doc load and clears on subsequent doc switch (W-P0-1)", async () => {
    const api: McpInboxApiPort = {
      listMcpProposals: vi.fn().mockResolvedValue({ api_version: "v1", schema_version: 1, proposals: [] }),
      previewMcpProposal: vi.fn().mockResolvedValue({
        api_version: "v1",
        proposal_id: "prop_dl_existing",
        kind: "topology_patch",
        status: "pending_approval",
        target_document_id: "doc_existing",
        preview_kind: "topology",
        proposed_document: SAMPLE_DOC,
        page_layouts: [],
        diff: { patch_summary: "Add S3 bucket" }
      } as never),
      decideMcpProposal: vi.fn(),
      listDocuments: vi.fn().mockResolvedValue([])
    };
    const latestDocRef: { current: LatestDocSnapshot } = {
      current: {
        docId: "",
        revision: 0,
        topoFp: "",
        fullFp: "",
        pageId: "",
        doc: null,
        layout: null
      }
    };

    const { result, rerender } = renderHook(
      ({ activeDocId }: { activeDocId: string }) =>
        useMcpInbox({
          api,
          activeDocId,
          activeRevision: 1,
          activePageId: "page_main",
          fallbackLayout: null,
          busy: false,
          latestDocRef,
          deepLinkProposalId: "prop_dl_existing",
          onClearDeepLinkProposal: vi.fn(),
          refreshAll: vi.fn().mockResolvedValue(undefined),
          triggerFit: vi.fn(),
          setActiveTab: vi.fn(),
          setBusy: vi.fn(),
          showInfo: vi.fn(),
          showError: vi.fn(),
          onClearOtherPreviews: vi.fn()
        }),
      { initialProps: { activeDocId: "" } }
    );

    await waitFor(() => expect(result.current.mcpPreview?.proposal_id).toBe("prop_dl_existing"));
    expect(result.current.inboxOpen).toBe(true);

    // Cold-boot workspace loads existing document -> must NOT wipe deep-link preview.
    latestDocRef.current = { ...latestDocRef.current, docId: "doc_existing", revision: 1, doc: SAMPLE_DOC };
    rerender({ activeDocId: "doc_existing" });
    await waitFor(() => expect(api.listMcpProposals).toHaveBeenCalledTimes(3));
    expect(result.current.mcpPreview?.proposal_id).toBe("prop_dl_existing");

    // Switching to another document after boot clears the preview.
    rerender({ activeDocId: "doc_other" });
    await waitFor(() => expect(result.current.mcpPreview).toBeNull());
  });
});
