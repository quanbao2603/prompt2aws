/**
 * Model selection key parsing shared by both eager app shell and lazy workbench chunks.
 * Lives under `src/api/` so Vite routes it into the shared `canvas-adapter` chunk.
 */

export function parseModelSelectionKey(modelKey: string): {
  provider?: string;
  model_profile_id?: string;
} {
  if (!modelKey) return {};
  if (modelKey.startsWith("profile:")) {
    return { model_profile_id: modelKey.slice("profile:".length) };
  }
  return { provider: modelKey };
}
