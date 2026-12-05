/**
 * RAM-only AI session model profile state & CRUD/test handlers (`AGENTS.md` §7.3).
 */

import { useCallback, useState } from "react";

import type { AiApiPort } from "../api/client";
import type {
  SaveSessionModelInput,
  SessionModelProfile,
  TestSessionModelInput
} from "../api/types";

export interface ResolvedModelTarget {
  key: string;
  provider: string;
  model?: string;
  modelProfileId?: string;
  label: string;
}

export function resolveModelSelection(
  selectedModelKey: string,
  sessionModels: readonly SessionModelProfile[],
  hiddenBuiltins: readonly string[]
): ResolvedModelTarget | null {
  const showMock = !hiddenBuiltins.includes("builtin:mock");
  const showOllama = !hiddenBuiltins.includes("builtin:ollama");

  const toProfileTarget = (profile: SessionModelProfile): ResolvedModelTarget => ({
    key: `profile:${profile.id}`,
    provider: profile.protocol,
    model: profile.model_id,
    modelProfileId: profile.id,
    label: `${profile.model_id} · ${profile.provider_preset}`
  });
  const mockTarget: ResolvedModelTarget = {
    key: "builtin:mock",
    provider: "mock",
    model: undefined,
    modelProfileId: undefined,
    label: "Mock (Offline)"
  };
  const ollamaTarget: ResolvedModelTarget = {
    key: "builtin:ollama",
    provider: "ollama",
    model: "llama3.1:8b",
    modelProfileId: undefined,
    label: "Ollama — llama3.1:8b (Local)"
  };

  if (selectedModelKey.startsWith("profile:")) {
    const id = selectedModelKey.slice("profile:".length);
    const hit = sessionModels.find((m) => m.id === id);
    if (hit) return toProfileTarget(hit);
  }
  if (selectedModelKey === "builtin:ollama" && showOllama) return ollamaTarget;
  if (selectedModelKey === "builtin:mock" && showMock) return mockTarget;

  if (sessionModels.length > 0) return toProfileTarget(sessionModels[0]);
  if (showMock) return mockTarget;
  if (showOllama) return ollamaTarget;
  return null;
}

export function useSessionModels(api: AiApiPort, showInfo: (msg: string) => void) {
  const [sessionModels, setSessionModels] = useState<SessionModelProfile[]>([]);
  const [selectedModelKey, setSelectedModelKey] = useState<string>("builtin:mock");
  const [hiddenBuiltins, setHiddenBuiltins] = useState<string[]>([]);

  const handleSaveSessionModel = useCallback(
    async (input: SaveSessionModelInput): Promise<SessionModelProfile> => {
      const res = await api.saveSessionModel(input);
      setSessionModels(res.models);
      setSelectedModelKey(`profile:${res.model.id}`);
      showInfo(
        `Configured AI model "${res.model.model_id}" (${res.model.provider_preset}) in server RAM.`
      );
      return res.model;
    },
    [api, showInfo]
  );

  const handleDeleteSessionModel = useCallback(
    async (id: string): Promise<void> => {
      const res = await api.deleteSessionModel(id);
      setSessionModels(res.models);
      setSelectedModelKey((prev) => (prev === `profile:${id}` ? "builtin:mock" : prev));
      showInfo("Removed custom AI model and wiped its RAM key.");
    },
    [api, showInfo]
  );

  const handleTestSessionModel = useCallback(
    (input: TestSessionModelInput) => api.testSessionModel(input),
    [api]
  );

  return {
    sessionModels,
    setSessionModels,
    selectedModelKey,
    setSelectedModelKey,
    hiddenBuiltins,
    setHiddenBuiltins,
    handleSaveSessionModel,
    handleDeleteSessionModel,
    handleTestSessionModel
  };
}
