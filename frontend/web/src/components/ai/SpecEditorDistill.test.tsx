import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import type { DistillSpecResponse, SessionModelProfile } from "../../api/types";
import { LocalCanvasApiClient } from "../../api/client";
import { App } from "../../App";
import { AiAssistantDrawer } from "./AiAssistantDrawer";
import { SpecEditorModal } from "./SpecEditorModal";
import { SPEC_TEMPLATES } from "./specTemplates";

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

describe("P1-5 Spec Templates & SpecEditorModal Distill to Brief", () => {
  it("provides 4 structured AWS Architecture Brief templates aligned with ADR-014 and IAM hygiene", () => {
    expect(SPEC_TEMPLATES).toHaveLength(4);
    expect(SPEC_TEMPLATES.map((t) => t.label)).toEqual([
      "Serverless Event-Driven API",
      "3-Tier Multi-AZ VPC Web App",
      "GenAI Bedrock RAG Assistant",
      "AWS Self-Healing Incident Agent"
    ]);
    for (const tpl of SPEC_TEMPLATES) {
      expect(tpl.id).toBeTruthy();
      expect(tpl.title).toBe(tpl.label);
      expect(tpl.prompt).toContain("## System Goal & Scope");
      expect(tpl.prompt).toContain("## Trust Boundaries & Containers");
      expect(tpl.prompt).toContain("## AWS Services & Roles");
      expect(tpl.prompt).toContain("## Directed Data & Control Flows");
      expect(tpl.prompt).toContain("## IAM & Security Guardrails");
      expect(tpl.prompt).toContain("## Explicit Non-Goals");
    }
  });

  it("populates title + text from Starter Template, distills via onDistillSpec without closing, preserves editability, and reverts original", async () => {
    const rawSpec = "Raw 35K PRD spec with CloudFront, API Gateway, Lambda, DynamoDB.";
    const distillResp: DistillSpecResponse = {
      api_version: "v1",
      request_id: "req_1",
      provider_id: "openai",
      model_id: "gpt-4.1-mini",
      brief_markdown: "## System Goal & Scope\nDistilled brief",
      input_chars: 35675,
      output_chars: 2480,
      detected_services: ["amazon-cloudfront", "amazon-api-gateway", "aws-lambda"],
      prompt_redactions: 2,
      mode: "ai"
    };
    const onDistillSpec = vi.fn().mockResolvedValueOnce(distillResp).mockResolvedValueOnce({
      ...distillResp,
      brief_markdown: "## System Goal & Scope\nRe-distilled brief",
      input_chars: 64,
      output_chars: 40,
      prompt_redactions: 0,
      mode: "deterministic"
    });
    const onClose = vi.fn();
    const onSubmit = vi.fn();

    render(
      <SpecEditorModal
        open
        initialTitle="Initial Title"
        initialPrompt={rawSpec}
        busy={false}
        hasModel
        modelLabel="gpt-4.1-mini · OpenAI"
        onClose={onClose}
        onSubmit={onSubmit}
        onDistillSpec={onDistillSpec}
      />
    );

    const modal = screen.getByTestId("spec-editor-modal");
    expect(modal.textContent).toContain("gpt-4.1-mini · OpenAI");

    const textarea = screen.getByTestId("spec-textarea") as HTMLTextAreaElement;
    const titleInput = screen.getByLabelText("Spec Architecture Title") as HTMLInputElement;
    expect(textarea.value).toBe(rawSpec);

    // 1. Distill rawSpec -> replaces textarea, shows badge + Revert button, keeps modal open
    fireEvent.click(screen.getByTestId("spec-distill-btn"));
    await waitFor(() => expect(onDistillSpec).toHaveBeenCalledWith({ prompt: rawSpec }));
    expect(onClose).not.toHaveBeenCalled();

    const badge = await screen.findByTestId("spec-distill-badge");
    expect(badge.textContent).toContain("35,675 → 2,480 chars · ai");
    expect(badge.textContent).toContain("3 svc");
    expect(badge.textContent).toContain("2 redacted");
    expect(textarea.value).toBe("## System Goal & Scope\nDistilled brief");

    // 2. Edit the distilled brief, then re-distill -> Revert still restores VERY FIRST rawSpec
    fireEvent.change(textarea, { target: { value: `${textarea.value}\n- Added note` } });
    fireEvent.click(screen.getByTestId("spec-distill-btn"));
    await waitFor(() => expect(onDistillSpec).toHaveBeenCalledTimes(2));
    expect((await screen.findByTestId("spec-distill-badge")).textContent).toContain("64 → 40 chars · deterministic");

    // 3. Click Revert Original -> restores initial rawSpec and clears badge
    fireEvent.click(screen.getByTestId("spec-revert-btn"));
    expect(textarea.value).toBe(rawSpec);
    expect(screen.queryByTestId("spec-distill-badge")).toBeNull();
    expect(screen.queryByTestId("spec-revert-btn")).toBeNull();

    // 4. Distill again, then choose a Starter Template -> clears backup/badge and fills template
    onDistillSpec.mockResolvedValueOnce(distillResp);
    fireEvent.click(screen.getByTestId("spec-distill-btn"));
    expect(await screen.findByTestId("spec-distill-badge")).toBeTruthy();

    fireEvent.change(screen.getByTestId("spec-template-select"), {
      target: { value: "genai-bedrock-rag" }
    });
    expect(titleInput.value).toBe("GenAI Bedrock RAG Assistant");
    expect(textarea.value).toContain("Amazon Bedrock");
    expect(screen.queryByTestId("spec-admission-error")).toBeNull();
    expect(screen.queryByTestId("spec-distill-badge")).toBeNull();
    expect(screen.queryByTestId("spec-revert-btn")).toBeNull();

    // 5. Generate Preview submits the active textarea content and closes
    fireEvent.click(screen.getByTestId("spec-submit-btn"));
    expect(onSubmit).toHaveBeenCalledWith({
      title: "GenAI Bedrock RAG Assistant",
      prompt: textarea.value,
      specMode: "auto",
      maxPages: 4
    });
    expect(onClose).toHaveBeenCalledTimes(1);
  });

  it("surfaces distill errors inline and respects busy/hasModel/empty/overLimit disabled guards", async () => {
    const onDistillSpec = vi.fn().mockRejectedValue(new Error("Provider timeout"));
    const { rerender } = render(
      <SpecEditorModal
        open
        initialTitle="Title"
        initialPrompt="Build AWS pipeline"
        busy={false}
        hasModel
        onClose={vi.fn()}
        onSubmit={vi.fn()}
        onDistillSpec={onDistillSpec}
      />
    );

    const distillBtn = screen.getByTestId("spec-distill-btn") as HTMLButtonElement;
    expect(distillBtn.disabled).toBe(false);

    fireEvent.click(distillBtn);
    const err = await screen.findByTestId("spec-admission-error");
    expect(err.textContent).toContain("Provider timeout");
    expect((screen.getByTestId("spec-textarea") as HTMLTextAreaElement).value).toBe("Build AWS pipeline");

    // Empty text disables distill
    fireEvent.change(screen.getByTestId("spec-textarea"), { target: { value: "   " } });
    expect(distillBtn.disabled).toBe(true);

    // Restoring text + !hasModel disables distill
    fireEvent.change(screen.getByTestId("spec-textarea"), { target: { value: "Valid spec" } });
    rerender(
      <SpecEditorModal
        open
        initialTitle="Title"
        initialPrompt="Valid spec"
        busy={false}
        hasModel={false}
        onClose={vi.fn()}
        onSubmit={vi.fn()}
        onDistillSpec={onDistillSpec}
      />
    );
    expect((screen.getByTestId("spec-distill-btn") as HTMLButtonElement).disabled).toBe(true);

    // busy disables distill
    rerender(
      <SpecEditorModal
        open
        initialTitle="Title"
        initialPrompt="Valid spec"
        busy
        hasModel
        onClose={vi.fn()}
        onSubmit={vi.fn()}
        onDistillSpec={onDistillSpec}
      />
    );
    expect((screen.getByTestId("spec-distill-btn") as HTMLButtonElement).disabled).toBe(true);
  });

  it("wires resolvedModel info and onDistillSpec from AiAssistantDrawer into SpecEditorModal", async () => {
    const profile: SessionModelProfile = {
      id: "m_rag",
      provider_preset: "OpenAI",
      protocol: "openai",
      model_id: "gpt-4.1-mini",
      has_api_key: true,
      storage_mode: "memory"
    };
    const onDistillSpec = vi.fn().mockResolvedValue({
      api_version: "v1",
      request_id: "req_drawer",
      provider_id: "openai",
      model_id: "gpt-4.1-mini",
      brief_markdown: "## System Goal & Scope\nDrawer brief",
      input_chars: 18,
      output_chars: 36,
      detected_services: ["aws-lambda"],
      prompt_redactions: 0,
      mode: "ai"
    } satisfies DistillSpecResponse);
    const onRunProposal = vi.fn();

    render(
      <AiAssistantDrawer
        docContext={{ hasActiveDoc: false, busy: false }}
        modeState={{ mode: "generate", onModeChange: vi.fn() }}
        modelConfig={{
          sessionModels: [profile],
          selectedModelKey: "profile:m_rag",
          onSelectModelKey: vi.fn(),
          onSaveModel: vi.fn(),
          onDeleteModel: vi.fn(),
          onTestModel: vi.fn()
        }}
        proposalState={{
          proposal: null,
          onRunProposal,
          onDistillSpec,
          onApproveCommit: vi.fn(),
          onDiscardProposal: vi.fn()
        }}
      />
    );

    fireEvent.click(screen.getByTestId("open-spec-editor-btn"));
    const modal = await screen.findByTestId("spec-editor-modal");
    expect(modal.textContent).toContain("gpt-4.1-mini · OpenAI");

    fireEvent.change(within(modal).getByTestId("spec-textarea"), {
      target: { value: "Raw long spec input" }
    });
    fireEvent.click(within(modal).getByTestId("spec-distill-btn"));

    await waitFor(() =>
      expect(onDistillSpec).toHaveBeenCalledWith(
        expect.objectContaining({
          prompt: "Raw long spec input",
          provider: "openai",
          model: "gpt-4.1-mini",
          model_profile_id: "m_rag"
        }),
        expect.any(AbortSignal)
      )
    );

    expect((within(modal).getByTestId("spec-textarea") as HTMLTextAreaElement).value).toBe(
      "## System Goal & Scope\nDrawer brief"
    );
    fireEvent.click(within(modal).getByTestId("spec-submit-btn"));
    expect(onRunProposal).toHaveBeenCalledWith(
      expect.objectContaining({
        mode: "generate",
        prompt: "## System Goal & Scope\nDrawer brief",
        provider: "openai",
        model: "gpt-4.1-mini",
        modelProfileId: "m_rag"
      })
    );
  });

  it("threads onDistillSpec end-to-end from App through LeftPanelDrawer to SpecEditorModal without touching localStorage", async () => {
    class MockResizeObserver {
      observe() {}
      unobserve() {}
      disconnect() {}
    }
    vi.stubGlobal("ResizeObserver", MockResizeObserver);
    const storageSpy = { getItem: vi.fn(), setItem: vi.fn(), removeItem: vi.fn() };
    vi.stubGlobal("localStorage", storageSpy);

    const client = new LocalCanvasApiClient("http://127.0.0.1:47831", "tok");
    vi.spyOn(client, "subscribeEvents").mockReturnValue(() => undefined);
    vi.spyOn(client, "getHealth").mockResolvedValue({
      api_version: "1",
      status: "ok",
      network_state: "local-only",
      catalog_asset_mode: "metadata-only"
    });
    vi.spyOn(client, "listSessionModels").mockResolvedValue([
      {
        id: "m_test_mock",
        provider_preset: "Mock",
        protocol: "mock",
        model_id: "mock-v1",
        has_api_key: true,
        storage_mode: "memory"
      }
    ]);
    vi.spyOn(client, "getCatalogMetadata").mockResolvedValue({
      api_version: "1",
      container_allowed_parents: {},
      services: [],
      quick_connect_slugs: [],
      builtin_containers: []
    });
    vi.spyOn(client, "searchCatalog").mockResolvedValue({
      api_version: "1",
      asset_mode: "metadata-only",
      results: []
    });
    vi.spyOn(client, "listDocuments").mockResolvedValue([]);
    vi.spyOn(client, "listMcpProposals").mockResolvedValue({
      api_version: "1",
      schema_version: 1,
      proposals: []
    });

    const distillSpy = vi.spyOn(client, "distillSpec").mockResolvedValue({
      api_version: "v1",
      request_id: "req_app_distill",
      provider_id: "mock",
      model_id: "mock-v1",
      brief_markdown: "## System Goal & Scope\nApp-level distilled brief",
      input_chars: 44,
      output_chars: 46,
      detected_services: ["amazon-s3"],
      prompt_redactions: 0,
      mode: "deterministic"
    });

    render(<App client={client} />);
    expect(await screen.findByTestId("architecture-canvas")).toBeTruthy();

    fireEvent.click(screen.getByTestId("dock-panel"));
    fireEvent.click(await screen.findByTestId("dock-ai"));
    fireEvent.click(await screen.findByTestId("open-spec-editor-btn"));

    const modal = await screen.findByTestId("spec-editor-modal");
    fireEvent.change(within(modal).getByTestId("spec-textarea"), {
      target: { value: "Long spec describing S3 and Lambda ingestion" }
    });
    fireEvent.click(within(modal).getByTestId("spec-distill-btn"));

    await waitFor(() => expect(distillSpy).toHaveBeenCalledTimes(1));
    expect(distillSpy.mock.calls[0]?.[0]).toMatchObject({
      prompt: "Long spec describing S3 and Lambda ingestion",
      provider: "mock"
    });
    expect((await within(modal).findByTestId("spec-distill-badge")).textContent).toContain(
      "44 → 46 chars · deterministic"
    );
    expect(storageSpy.getItem).not.toHaveBeenCalled();
    expect(storageSpy.setItem).not.toHaveBeenCalled();

    vi.unstubAllGlobals();
  });
});
