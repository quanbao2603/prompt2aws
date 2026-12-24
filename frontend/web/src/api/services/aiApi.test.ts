import { describe, expect, it, vi } from "vitest";

import { createAiApi } from "./aiApi";
import { AI_REQUEST_TIMEOUT_MS } from "../transport";

describe("createAiApi.saveSessionModel reasoning_effort & max_output_tokens", () => {
  it("forwards reasoning_effort and max_output_tokens and preserves explicit null when clearing", async () => {
    const requestJson = vi.fn().mockResolvedValue({
      model: {
        id: "m_reason_1",
        provider_preset: "OpenAI Compatible",
        protocol: "openai_compatible",
        model_id: "deepseek-v4.1-flash-req",
        has_api_key: true,
        storage_mode: "memory",
        reasoning_effort: "none",
        max_output_tokens: 16384
      },
      models: []
    });
    const aiApi = createAiApi({
      requestJson
    });

    await aiApi.saveSessionModel({
      provider_preset: "OpenAI Compatible",
      protocol: "openai_compatible",
      model_id: "deepseek-v4.1-flash-req",
      api_key: "sk-test",
      reasoning_effort: "none",
      max_output_tokens: 16384
    });

    expect(JSON.parse(String(requestJson.mock.calls[0]?.[1]?.body))).toEqual({
      provider_preset: "OpenAI Compatible",
      protocol: "openai_compatible",
      model_id: "deepseek-v4.1-flash-req",
      api_key: "sk-test",
      reasoning_effort: "none",
      max_output_tokens: 16384
    });

    await aiApi.saveSessionModel({
      id: "m_reason_1",
      provider_preset: "OpenAI Compatible",
      protocol: "openai_compatible",
      model_id: "deepseek-v4.1-flash-req",
      reasoning_effort: null,
      max_output_tokens: null
    });

    expect(JSON.parse(String(requestJson.mock.calls[1]?.[1]?.body))).toEqual({
      id: "m_reason_1",
      provider_preset: "OpenAI Compatible",
      protocol: "openai_compatible",
      model_id: "deepseek-v4.1-flash-req",
      reasoning_effort: null,
      max_output_tokens: null
    });
  });

  it("posts distillSpec to /api/v1/ai/distill-spec with AI_REQUEST_TIMEOUT_MS and optional fields", async () => {
    const requestJson = vi.fn().mockResolvedValue({
      api_version: "v1",
      request_id: "req_distill_1",
      provider_id: "openai",
      model_id: "gpt-4.1-mini",
      brief_markdown: "## System Goal & Scope\nDistilled brief",
      input_chars: 12000,
      output_chars: 420,
      detected_services: ["amazon-api-gateway", "aws-lambda"],
      prompt_redactions: 1,
      mode: "ai"
    });
    const aiApi = createAiApi({
      requestJson
    });
    const controller = new AbortController();

    const res = await aiApi.distillSpec(
      {
        prompt: "Long PRD text...",
        provider: "openai",
        model: " gpt-4.1-mini ",
        model_profile_id: "m_1",
        request_id: "req_distill_1"
      },
      controller.signal
    );

    expect(res.mode).toBe("ai");
    expect(res.detected_services).toEqual(["amazon-api-gateway", "aws-lambda"]);
    expect(requestJson).toHaveBeenCalledWith("/api/v1/ai/distill-spec", {
      method: "POST",
      timeoutMs: AI_REQUEST_TIMEOUT_MS,
      signal: controller.signal,
      body: JSON.stringify({
        prompt: "Long PRD text...",
        provider: "openai",
        model: "gpt-4.1-mini",
        model_profile_id: "m_1",
        request_id: "req_distill_1"
      })
    });

    await aiApi.distillSpec({ prompt: "Offline PRD", provider: "mock", model: "   " });
    expect(JSON.parse(String(requestJson.mock.calls[1]?.[1]?.body))).toEqual({
      prompt: "Offline PRD",
      provider: "mock"
    });
  });

  it("uses AI_REQUEST_TIMEOUT_MS and forwards reasoning_effort in testSessionModel", async () => {
    const requestJson = vi.fn().mockResolvedValue({
      provider: "openai_compatible",
      ok: true,
      status: "connected",
      message: "Connected",
      latency_ms: 120
    });
    const aiApi = createAiApi({ requestJson });

    await aiApi.testSessionModel({
      protocol: "openai_compatible",
      model_id: "DEEPSEEK",
      api_key: "sk-test",
      base_url: "https://proxy.example.com/v1/chat/completions",
      reasoning_effort: "high"
    });

    expect(requestJson).toHaveBeenCalledWith("/api/v1/session/models/test", {
      method: "POST",
      timeoutMs: AI_REQUEST_TIMEOUT_MS,
      body: JSON.stringify({
        protocol: "openai_compatible",
        model_id: "DEEPSEEK",
        api_key: "sk-test",
        base_url: "https://proxy.example.com/v1/chat/completions",
        reasoning_effort: "high"
      })
    });
  });
});
