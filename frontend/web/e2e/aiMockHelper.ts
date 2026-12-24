import type { Page } from "@playwright/test";

/**
 * Exposes a synthetic offline `mock` model profile for E2E tests without changing
 * the production default (zero built-in models in UI).
 * Proposals sent with `model_profile_id: "e2e_mock"` have that field stripped so
 * the real Rust server resolves `provider: "mock"` cleanly.
 */
export async function enableE2eOfflineMockModel(page: Page): Promise<void> {
  await page.route("**/api/v1/session/models", async (route) => {
    if (route.request().method() !== "GET") {
      await route.continue();
      return;
    }
    const response = await route.fetch();
    const json = (await response.json()) as {
      api_version?: string;
      models?: Array<Record<string, unknown>>;
    };
    const models = Array.isArray(json.models) ? [...json.models] : [];
    if (!models.some((m) => m.id === "e2e_mock")) {
      models.push({
        id: "e2e_mock",
        provider_preset: "E2E Mock",
        protocol: "mock",
        model_id: "mock-semantic-v1",
        has_api_key: true,
        storage_mode: "memory"
      });
    }
    await route.fulfill({
      response,
      json: { ...json, models }
    });
  });

  const stripSyntheticProfileId = async (route: Parameters<Parameters<Page["route"]>[1]>[0]) => {
    if (route.request().method() !== "POST") {
      await route.continue();
      return;
    }
    const body = route.request().postDataJSON() as Record<string, unknown> | null;
    if (body && body.model_profile_id === "e2e_mock") {
      const next = { ...body };
      delete next.model_profile_id;
      await route.continue({ postData: JSON.stringify(next) });
      return;
    }
    await route.continue();
  };

  await page.route("**/api/v1/documents/*/ai/propose", stripSyntheticProfileId);
  await page.route("**/api/v1/documents/generate", stripSyntheticProfileId);
  await page.route("**/api/v1/documents/*/ai/ask", stripSyntheticProfileId);
  await page.route("**/api/v1/ai/distill-spec", stripSyntheticProfileId);
}
