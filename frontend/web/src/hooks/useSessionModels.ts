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

  const syncModels = useCallback((models: SessionModelProfile[]) => {
    sessionModelsRef.current = models;
    setSessionModelsState(models);
  }, []);

  const handleSaveSessionModel = useCallback(
    async (input: SaveSessionModelInput): Promise<SessionModelProfile> =>
      (await import("./aiArchitectActions")).execSaveSessionModel(
        api,
        input,
        syncModels,
        setSelectedModelKey,
        showInfo
      ),
    [api, syncModels, showInfo]
  );

  const handleDeleteSessionModel = useCallback(
    async (id: string): Promise<void> =>
      (await import("./aiArchitectActions")).execDeleteSessionModel(
        api,
        id,
        syncModels,
        setSelectedModelKey,
        showInfo
      ),
    [api, syncModels, showInfo]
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
