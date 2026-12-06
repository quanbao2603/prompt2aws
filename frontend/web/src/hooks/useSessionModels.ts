/**
 * RAM-only AI session model profile state & CRUD/test handlers (`AGENTS.md` §7.3).
 */

import { useCallback, useRef, useState } from "react";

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

  const readyProfile = sessionModels.find((m) => m.has_api_key === true);
  if (readyProfile) return toProfileTarget(readyProfile);
  if (showMock) return mockTarget;
  if (showOllama) return ollamaTarget;
  return null;
}

export function useSessionModels(api: AiApiPort, showInfo: (msg: string) => void) {
  const [sessionModels, setSessionModelsState] = useState<SessionModelProfile[]>([]);
  const sessionModelsRef = useRef<SessionModelProfile[]>([]);
  const [selectedModelKey, setSelectedModelKey] = useState<string>("builtin:mock");
  const [hiddenBuiltins, setHiddenBuiltins] = useState<string[]>([]);

  const setSessionModels = useCallback((next: React.SetStateAction<SessionModelProfile[]>) => {
    const resolved = typeof next === "function" ? next(sessionModelsRef.current) : next;
    sessionModelsRef.current = resolved;
    setSessionModelsState(resolved);
    setSelectedModelKey((curKey) => {
      if (curKey.startsWith("profile:")) {
        const curId = curKey.slice("profile:".length);
        if (resolved.some((m) => m.id === curId)) return curKey;
      }
      if (curKey === "builtin:mock" || !curKey || curKey.startsWith("profile:")) {
        const autoReady = resolved.find((m) => m.has_api_key === true);
        if (autoReady) return `profile:${autoReady.id}`;
        return "builtin:mock";
      }
      return curKey;
    });
  }, []);

  const handleSaveSessionModel = useCallback(
    async (input: SaveSessionModelInput): Promise<SessionModelProfile> => {
      const res = await api.saveSessionModel(input);
      sessionModelsRef.current = res.models;
      setSessionModelsState(res.models);
      if (input.clear_api_key) {
        setSelectedModelKey((prev) =>
          prev === `profile:${res.model.id}` && !res.model.has_api_key ? "builtin:mock" : prev
        );
        showInfo(`Deleted API key for "${res.model.model_id}".`);
      } else {
        if (res.model.has_api_key === true || res.model.protocol === "ollama") {
          setSelectedModelKey(`profile:${res.model.id}`);
        }
        const storageLabel = res.model.storage_mode === "keyring" ? "OS Keyring" : "server RAM";
        showInfo(
          `Configured AI model "${res.model.model_id}" (${res.model.provider_preset}) in ${storageLabel}.`
        );
      }
      return res.model;
    },
    [api, showInfo]
  );

  const handleDeleteSessionModel = useCallback(
    async (id: string): Promise<void> => {
      const res = await api.deleteSessionModel(id);
      sessionModelsRef.current = res.models;
      setSessionModelsState(res.models);
      setSelectedModelKey((prev) => (prev === `profile:${id}` ? "builtin:mock" : prev));
      showInfo("Removed custom AI model and wiped its stored key.");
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
