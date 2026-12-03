import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { expect, test } from "@playwright/test";

const here = path.dirname(fileURLToPath(import.meta.url));
const repoRoot = path.resolve(here, "..", "..", "..");
const sampleYamlFixture = path.join(repoRoot, "fixtures", "schema", "shorthand-single-page.p2a.yaml");

test.describe("prompt2aws Local Web Canvas Production E2E (P0.2)", () => {
  test("empty DB bootstrap -> sample -> drag pin preserves topology -> reload -> YAML import -> AI mock -> exports -> A11y", async ({
    page
  }) => {
    const pageErrors = [];
    page.on("pageerror", (err) => pageErrors.push(err.message));

    // 1. Open server on fresh empty DB.
    await page.goto("/");
    await expect(page.locator("header")).toBeVisible();
    await expect(page.locator("main[aria-label='Architecture Workspace']")).toBeVisible();

    // Assert zero browser storage usage (localStorage & sessionStorage stay completely empty).
    const storageCounts = await page.evaluate(() => ({
      local: window.localStorage.length,
      session: window.sessionStorage.length
    }));
    expect(storageCounts).toEqual({ local: 0, session: 0 });

    // 2. Load AWS Example ("AWS Workload (VPC + ALB + ECS + RDS)").
    await page.getByRole("button", { name: /\+ Sample/i }).click();
    await page.getByRole("button", { name: /AWS Workload \(VPC \+ ALB \+ ECS \+ RDS\)/i }).click();

    await expect(page.getByTestId("status-banner")).toContainText("Loaded AWS example");
    const main = page.locator("main[aria-label='Architecture Workspace']");
    const awsNodes = page.locator(".react-flow__node-awsService");
    await expect(awsNodes.first()).toBeVisible();
    const exampleNodeId = await awsNodes.first().getAttribute("data-id");
    expect(exampleNodeId).toBeTruthy();

    // 2b. Delete a node in the Example -> reload -> verify Example AUTO-RESETS cleanly back to pristine state!
    await page.locator(`.react-flow__node[data-id='${exampleNodeId}']`).click({ force: true });
    await page.keyboard.press("Delete");
    await expect(page.getByTestId("status-banner")).toContainText(`Deleted node "${exampleNodeId}"`);
    await expect(page.locator(`.react-flow__node[data-id='${exampleNodeId}']`)).toHaveCount(0);

    await page.reload();
    await expect(page.getByTestId("status-banner")).toContainText("Reset AWS example");
    await expect(page.locator(`.react-flow__node[data-id='${exampleNodeId}']`)).toHaveCount(1);

    // 2c. Click "Save Copy" to create a persistent User Project (all edits survive reload).
    await page.getByRole("button", { name: /Save Copy/i }).click();
    await expect(page.getByTestId("status-banner")).toContainText("Saved persistent copy");

    const initialTopoFp = await main.getAttribute("data-topology-fingerprint");
    const initialRev = Number(await main.getAttribute("data-document-revision"));
    expect(initialTopoFp).toBeTruthy();
    expect(initialRev).toBeGreaterThanOrEqual(0);

    await expect(awsNodes.first()).toBeVisible();
    const firstNode = awsNodes.first();
    const draggedNodeId = await firstNode.getAttribute("data-id");
    const secondNodeId = await awsNodes.nth(1).getAttribute("data-id");
    expect(draggedNodeId).toBeTruthy();
    expect(secondNodeId).toBeTruthy();

    // 3. Drag a node -> verify topology fingerprint is UNCHANGED while revision increases & pin persists across reload.
    const boxBefore = await firstNode.boundingBox();
    expect(boxBefore).not.toBeNull();
    if (boxBefore) {
      await page.mouse.move(boxBefore.x + boxBefore.width / 2, boxBefore.y + boxBefore.height / 2);
      await page.mouse.down();
      await page.mouse.move(boxBefore.x + boxBefore.width / 2 + 80, boxBefore.y + boxBefore.height / 2 + 45, {
        steps: 8
      });
      await page.mouse.up();
    }

    await expect(page.getByTestId("status-banner")).toContainText("topology invariant preserved");
    const topoFpAfterDrag = await main.getAttribute("data-topology-fingerprint");
    const revAfterDrag = Number(await main.getAttribute("data-document-revision"));
    expect(topoFpAfterDrag).toBe(initialTopoFp);
    expect(revAfterDrag).toBeGreaterThan(initialRev);

    // 3b. Verify Ctrl + Left-drag pans the entire viewport smoothly without any floating toolbar.
    const vpLocator = page.locator(".react-flow__viewport");
    const transformBeforePan = await vpLocator.getAttribute("style");
    const canvasBox = await page.getByTestId("architecture-canvas").boundingBox();
    expect(canvasBox).not.toBeNull();
    if (canvasBox) {
      await page.keyboard.down("Control");
      await page.mouse.move(canvasBox.x + 120, canvasBox.y + 120);
      await page.mouse.down();
      await page.mouse.move(canvasBox.x + 200, canvasBox.y + 170, { steps: 5 });
      await page.mouse.up();
      await page.keyboard.up("Control");
    }
    const transformAfterPan = await vpLocator.getAttribute("style");
    expect(transformAfterPan).not.toBe(transformBeforePan);

    // 4. Reload browser on User Project and confirm pinned node remains persisted in canonical document layout_overrides.
    await page.reload();
    await expect(page.locator(".react-flow__node-awsService").first()).toBeVisible();
    const revAfterReload = Number(await main.getAttribute("data-document-revision"));
    expect(revAfterReload).toBe(revAfterDrag);
    const topoFpAfterReload = await main.getAttribute("data-topology-fingerprint");
    expect(topoFpAfterReload).toBe(initialTopoFp);

    // Click the dragged node via React Flow to confirm PropertiesPanel shows "Unpin" (proving pin survived reload).
    await page.locator(`.react-flow__node[data-id='${draggedNodeId}']`).click({ force: true });
    await expect(page.getByRole("button", { name: /Unpin/i })).toBeVisible();
    await expect(page.getByLabel("Parent Container")).toBeVisible();

    // 4b. Switch AWS Catalog to Groups filter and add a real Public Subnet Container (`op: add_container`).
    const containerCountBefore = await page.locator(".react-flow__node-awsContainer").count();
    await page.getByRole("button", { name: /^Groups$/ }).click();
    await page.getByRole("button", { name: "Add Public Subnet to canvas" }).click();
    await expect(page.getByTestId("status-banner")).toContainText('Added AWS container "Public Subnet" (public_subnet)');
    await expect(page.locator(".react-flow__node-awsContainer")).toHaveCount(containerCountBefore + 1);

    // 4c. Delete a node using keyboard Delete key on User Project -> verify deletion persists across page reload!
    await page.locator(`.react-flow__node[data-id='${secondNodeId}']`).click({ force: true });
    await page.keyboard.press("Delete");
    await expect(page.getByTestId("status-banner")).toContainText(`Deleted node "${secondNodeId}"`);
    await page.reload();
    await expect(page.locator(".react-flow__node-awsService").first()).toBeVisible();
    await expect(page.locator(`.react-flow__node[data-id='${secondNodeId}']`)).toHaveCount(0);
    await expect(page.locator(".react-flow__node-awsContainer")).toHaveCount(containerCountBefore + 1);

    // 5. AI Mock preview -> Approve & Commit.
    await page.getByRole("button", { name: /Propose Semantic Patch/i }).click();
    await expect(page.getByTestId("ai-proposal-card")).toBeVisible();
    await page.getByRole("button", { name: /Approve & Commit/i }).click();
    await expect(page.getByTestId("status-banner")).toContainText("Approved & committed AI proposal");

    // 6. Export SVG and Draw.io and assert real downloaded files contain valid content.
    await page.getByRole("button", { name: /Export/i }).click();
    const svgDownloadPromise = page.waitForEvent("download");
    await page.getByRole("button", { name: /Download SVG/i }).click();
    const svgDownload = await svgDownloadPromise;
    expect(svgDownload.suggestedFilename()).toMatch(/\.svg$/);
    const svgPath = await svgDownload.path();
    expect(svgPath).toBeTruthy();
    if (svgPath) {
      const svgText = fs.readFileSync(svgPath, "utf8");
      expect(svgText).toContain("<svg");
      expect(svgText).not.toContain("<foreignObject");
    }

    await page.getByRole("button", { name: /Export/i }).click();
    const drawioDownloadPromise = page.waitForEvent("download");
    await page.getByRole("button", { name: /Download Draw\.io/i }).click();
    const drawioDownload = await drawioDownloadPromise;
    expect(drawioDownload.suggestedFilename()).toMatch(/\.drawio$/);
    const drawioPath = await drawioDownload.path();
    expect(drawioPath).toBeTruthy();
    if (drawioPath) {
      const xmlText = fs.readFileSync(drawioPath, "utf8");
      expect(xmlText).toContain("<mxfile");
    }

    // 7. Import real .p2a.yaml fixture and verify Rust validation + load.
    expect(fs.existsSync(sampleYamlFixture)).toBe(true);
    await page.locator("input[type='file']").setInputFiles(sampleYamlFixture);
    await expect(page.getByTestId("status-banner")).toContainText("validated with Rust schema");

    // 8. Lazy-loaded Workbench tabs via compact Tools dropdown (Terraform + Pricing + JSON Download).
    await page.getByTestId("workbench-tools-trigger").click();
    await page.getByRole("menuitem", { name: /^Terraform/i }).click();
    await expect(page.getByText(/Terraform HCL Baseline/i)).toBeVisible();

    await page.getByTestId("workbench-tools-trigger").click();
    await page.getByRole("menuitem", { name: /^Pricing/i }).click();
    await expect(page.getByText(/Offline Monthly AWS Cost Estimate/i)).toBeVisible();
    const pricingDownloadPromise = page.waitForEvent("download");
    await page.getByRole("button", { name: /Download Report JSON/i }).click();
    const pricingDownload = await pricingDownloadPromise;
    expect(pricingDownload.suggestedFilename()).toMatch(/\.pricing\.json$/);

    // 8b. ECA Workbench tabs: Findings (Well-Architected + Guardrails + Offline HCL) and Drift (Compare Sources).
    await page.getByTestId("workbench-tools-trigger").click();
    await page.getByRole("menuitem", { name: /^Findings/i }).click();
    await expect(page.getByText(/AWS Well-Architected & Security\/Cost Guardrails/i)).toBeVisible();
    await expect(page.getByText(/Offline HCL Check/i)).toBeVisible();
    await expect(page.getByText(/PASS \(\d+ res\)/)).toBeVisible();

    await page.getByTestId("workbench-tools-trigger").click();
    await page.getByRole("menuitem", { name: /^Drift/i }).click();
    await expect(page.getByText(/Drift Detection & Controlled Bi-Directional Sync/i)).toBeVisible();
    await page.getByRole("button", { name: /Compare Sources/i }).click();
    await expect(page.getByText(/requires_approval=true/i)).toBeVisible();
    await expect(page.getByText(/Stale Candidates \(Protected\): \d+/)).toBeVisible();

    // 9. Accessibility: keyboard Tab focus reaches interactive controls & zero uncaught page errors.
    await page.keyboard.press("Tab");
    const activeTag = await page.evaluate(() => document.activeElement?.tagName ?? "");
    expect(["BUTTON", "SELECT", "INPUT", "TEXTAREA", "A", "DIV"]).toContain(activeTag);
    expect(pageErrors).toEqual([]);

    // Re-confirm zero browser storage after the entire user journey.
    const finalStorage = await page.evaluate(() => ({
      local: window.localStorage.length,
      session: window.sessionStorage.length
    }));
    expect(finalStorage).toEqual({ local: 0, session: 0 });
  });
});
