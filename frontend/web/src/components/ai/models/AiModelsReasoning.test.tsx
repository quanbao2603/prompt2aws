import { useState } from "react";
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import type { SaveSessionModelInput, SessionModelProfile } from "../../../api/types";
import { AddModelForm } from "./AddModelForm";
import { AiModelsSidebar } from "./AiModelsSidebar";
import { SessionModelCard } from "./ModelCard";

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

describe("P1-4 Reasoning Effort & Max Output Tokens UI", () => {
  it("keeps Advanced section collapsed by default, validates token bounds, and creates a profile with reasoning controls", async () => {
    const onSaveModel = vi.fn(async (input: SaveSessionModelInput): Promise<SessionModelProfile> => ({
      id: "m_new",
      provider_preset: input.provider_preset,
      protocol: input.protocol,
      model_id: input.model_id,
      base_url: input.base_url ?? null,
      has_api_key: Boolean(input.api_key),
      storage_mode: "memory",
      reasoning_effort: input.reasoning_effort ?? null,
      max_output_tokens: input.max_output_tokens ?? null
    }));
    const onStatusMessage = vi.fn();

    render(
      <AddModelForm
        busy={false}
        externalMessage={null}
        onStatusMessage={onStatusMessage}
        onSaveModel={onSaveModel}
        onTestModel={vi.fn()}
      />
    );

    const details = screen.getByTestId("model-form-advanced") as HTMLDetailsElement;
    expect(details.open).toBe(false);
    expect(screen.getByText("Advanced: Reasoning & Token Budget")).toBeTruthy();

    fireEvent.click(screen.getByText("Advanced: Reasoning & Token Budget"));
    const effortSelect = screen.getByLabelText("Reasoning Effort") as HTMLSelectElement;
    const maxTokensInput = screen.getByLabelText("Max Output Tokens") as HTMLInputElement;
    expect(effortSelect.value).toBe("auto");
    expect(maxTokensInput.value).toBe("");
    expect(maxTokensInput.placeholder).toBe("Default");

    // Reject out-of-range integer before calling onSaveModel.
    fireEvent.change(maxTokensInput, { target: { value: "256" } });
    fireEvent.click(screen.getByTestId("model-form-submit"));
    expect(onSaveModel).not.toHaveBeenCalled();
    expect(onStatusMessage).toHaveBeenCalledWith({
      kind: "err",
      text: "Max Output Tokens must be an integer between 512 and 65536."
    });

    // Reject fractional number as well.
    fireEvent.change(maxTokensInput, { target: { value: "1024.5" } });
    fireEvent.click(screen.getByTestId("model-form-submit"));
    expect(onSaveModel).not.toHaveBeenCalled();

    // Valid configuration submits reasoning_effort and max_output_tokens, then resets back to defaults.
    fireEvent.change(effortSelect, { target: { value: "none" } });
    fireEvent.change(maxTokensInput, { target: { value: "16384" } });
    fireEvent.change(screen.getByLabelText("API Key"), { target: { value: "sk-reason" } });
    fireEvent.click(screen.getByTestId("model-form-submit"));

    await waitFor(() => expect(onSaveModel).toHaveBeenCalledTimes(1));
    expect(onSaveModel.mock.calls[0]?.[0]).toMatchObject({
      model_id: "gpt-4.1-mini",
      reasoning_effort: "none",
      max_output_tokens: 16384
    });
    expect(effortSelect.value).toBe("auto");
    expect(maxTokensInput.value).toBe("");
  });

  it("populates editingProfile values, clears back to explicit null on edit, and resets on cancel", async () => {
    const profile: SessionModelProfile = {
      id: "m_edit_1",
      provider_preset: "OpenAI",
      protocol: "openai",
      model_id: "o3-mini",
      base_url: "https://api.openai.com/v1/chat/completions",
      has_api_key: true,
      storage_mode: "keyring",
      reasoning_effort: "high",
      max_output_tokens: 16384
    };
    const onSaveModel = vi.fn(async (input: SaveSessionModelInput): Promise<SessionModelProfile> => ({
      ...profile,
      reasoning_effort: input.reasoning_effort ?? null,
      max_output_tokens: input.max_output_tokens ?? null
    }));

    const Harness = () => {
      const [editing, setEditing] = useState<SessionModelProfile | null>(profile);
      return (
        <div>
          <button type="button" onClick={() => setEditing(profile)}>Re-edit</button>
          <AddModelForm
            busy={false}
            editingProfile={editing}
            externalMessage={null}
            onStatusMessage={vi.fn()}
            onCancelEdit={() => setEditing(null)}
            onSaveModel={onSaveModel}
            onTestModel={vi.fn()}
          />
        </div>
      );
    };

    render(<Harness />);
    const effortSelect = screen.getByLabelText("Reasoning Effort") as HTMLSelectElement;
    const maxTokensInput = screen.getByLabelText("Max Output Tokens") as HTMLInputElement;
    expect(effortSelect.value).toBe("high");
    expect(maxTokensInput.value).toBe("16384");

    // Cancel edit resets form states back to auto / empty.
    fireEvent.click(screen.getByTestId("model-form-cancel-edit"));
    expect(effortSelect.value).toBe("auto");
    expect(maxTokensInput.value).toBe("");

    // Re-enter edit and clear both back to defaults -> sends explicit null values.
    fireEvent.click(screen.getByText("Re-edit"));
    expect(effortSelect.value).toBe("high");
    expect(maxTokensInput.value).toBe("16384");
    fireEvent.change(effortSelect, { target: { value: "auto" } });
    fireEvent.change(maxTokensInput, { target: { value: "" } });
    fireEvent.click(screen.getByTestId("model-form-submit"));

    await waitFor(() => expect(onSaveModel).toHaveBeenCalledTimes(1));
    expect(onSaveModel.mock.calls[0]?.[0]).toEqual({
      id: "m_edit_1",
      provider_preset: "OpenAI",
      protocol: "openai",
      model_id: "o3-mini",
      base_url: "https://api.openai.com/v1/chat/completions",
      reasoning_effort: null,
      max_output_tokens: null
    });
  });

  it("renders effort and max token badges on SessionModelCard only when non-default", () => {
    const customProfile: SessionModelProfile = {
      id: "m_badges",
      provider_preset: "DeepSeek",
      protocol: "openai_compatible",
      model_id: "deepseek-v4.1-flash-req",
      has_api_key: true,
      storage_mode: "memory",
      reasoning_effort: "none",
      max_output_tokens: 16384
    };
    const defaultProfile: SessionModelProfile = {
      id: "m_default",
      provider_preset: "OpenAI",
      protocol: "openai",
      model_id: "gpt-4.1-mini",
      has_api_key: true,
      storage_mode: "keyring",
      reasoning_effort: "auto",
      max_output_tokens: null
    };

    render(
      <div>
        <SessionModelCard
          profile={customProfile}
          isSelected={false}
          isTesting={false}
          isDeleting={false}
          busy={false}
          onSelect={vi.fn()}
          onTest={vi.fn()}
          onDelete={vi.fn()}
        />
        <SessionModelCard
          profile={defaultProfile}
          isSelected={false}
          isTesting={false}
          isDeleting={false}
          busy={false}
          onSelect={vi.fn()}
          onTest={vi.fn()}
          onDelete={vi.fn()}
        />
      </div>
    );

    const customCard = screen.getByTestId("session-model-m_badges");
    expect(within(customCard).getByTestId("model-effort-badge-m_badges").textContent).toBe("effort: none");
    expect(within(customCard).getByTestId("model-max-tokens-badge-m_badges").textContent).toBe("max: 16384");

    const defaultCard = screen.getByTestId("session-model-m_default");
    expect(within(defaultCard).queryByTestId("model-effort-badge-m_default")).toBeNull();
    expect(within(defaultCard).queryByTestId("model-max-tokens-badge-m_default")).toBeNull();
  });

  it("preserves reasoning_effort and max_output_tokens when deleting stored key from AiModelsSidebar", async () => {
    const profile: SessionModelProfile = {
      id: "m_keep_meta",
      provider_preset: "Google",
      protocol: "gemini",
      model_id: "gemini-2.5-flash",
      has_api_key: true,
      storage_mode: "keyring",
      reasoning_effort: "low",
      max_output_tokens: 8192
    };
    const onSaveModel = vi.fn(async (): Promise<SessionModelProfile> => ({
      ...profile,
      has_api_key: false
    }));

    render(
      <AiModelsSidebar
        sessionModels={[profile]}
        selectedModelKey="profile:m_keep_meta"
        onSelectModelKey={vi.fn()}
        onSaveModel={onSaveModel}
        onDeleteModel={vi.fn()}
        onTestModel={vi.fn()}
      />
    );

    fireEvent.click(screen.getByTestId("delete-key-m_keep_meta"));
    await waitFor(() => expect(onSaveModel).toHaveBeenCalledTimes(1));
    expect(onSaveModel).toHaveBeenCalledWith({
      id: "m_keep_meta",
      provider_preset: "Google",
      protocol: "gemini",
      model_id: "gemini-2.5-flash",
      base_url: null,
      clear_api_key: true,
      reasoning_effort: "low",
      max_output_tokens: 8192
    });
  });

  it("forwards explicit reasoning_effort when clicking Test and omits it when Auto", async () => {
    const onTestModel = vi.fn().mockResolvedValue({
      provider: "openai",
      ok: true,
      status: "connected",
      message: "Connected",
      latency_ms: 88
    });

    render(
      <AddModelForm
        busy={false}
        externalMessage={null}
        onStatusMessage={vi.fn()}
        onSaveModel={vi.fn()}
        onTestModel={onTestModel}
      />
    );

    fireEvent.click(screen.getByText("Advanced: Reasoning & Token Budget"));
    const effortSelect = screen.getByLabelText("Reasoning Effort") as HTMLSelectElement;

    // Auto -> omitted
    fireEvent.click(screen.getByTestId("model-form-test"));
    await waitFor(() => expect(onTestModel).toHaveBeenCalledTimes(1));
    expect(onTestModel.mock.calls[0]?.[0]).not.toHaveProperty("reasoning_effort");

    // High -> forwarded
    fireEvent.change(effortSelect, { target: { value: "high" } });
    fireEvent.click(screen.getByTestId("model-form-test"));
    await waitFor(() => expect(onTestModel).toHaveBeenCalledTimes(2));
    expect(onTestModel.mock.calls[1]?.[0]).toMatchObject({ reasoning_effort: "high" });

    // None -> forwarded
    fireEvent.change(effortSelect, { target: { value: "none" } });
    fireEvent.click(screen.getByTestId("model-form-test"));
    await waitFor(() => expect(onTestModel).toHaveBeenCalledTimes(3));
    expect(onTestModel.mock.calls[2]?.[0]).toMatchObject({ reasoning_effort: "none" });
  });
});
