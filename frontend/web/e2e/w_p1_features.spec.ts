import { spawn, type ChildProcess } from "node:child_process";
import fs from "node:fs";
import net from "node:net";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { expect, test } from "@playwright/test";

const here = path.dirname(fileURLToPath(import.meta.url));
const webDir = path.resolve(here, "..");
const repoRoot = path.resolve(webDir, "..", "..");
const distDir = path.join(webDir, "dist");

function resolveServerBinary(): string {
  const envOverride = process.env.P2A_SERVER_BIN?.trim();
  if (envOverride && fs.existsSync(envOverride)) return envOverride;
  const ext = process.platform === "win32" ? ".exe" : "";
  const rawTargetDir = process.env.CARGO_TARGET_DIR?.trim();
  const cargoTargetDir = rawTargetDir
    ? path.isAbsolute(rawTargetDir)
      ? rawTargetDir
      : path.resolve(repoRoot, rawTargetDir)
    : undefined;
  const roots = cargoTargetDir ? [cargoTargetDir, path.join(repoRoot, "target")] : [path.join(repoRoot, "target")];
  const candidates = Array.from(
    new Set(
      roots.flatMap((r) => [path.join(r, "debug", `prompt2aws-server${ext}`), path.join(r, "release", `prompt2aws-server${ext}`)])
    )
  );
  const found = candidates.find((p) => fs.existsSync(p));
  if (!found) throw new Error(`prompt2aws-server not found. Checked:\n${candidates.join("\n")}`);
  return found;
}

function allocateFreePort(): Promise<number> {
  return new Promise((resolve, reject) => {
    const srv = net.createServer();
    srv.unref();
    srv.on("error", reject);
    srv.listen(0, "127.0.0.1", () => {
      const addr = srv.address();
      if (!addr || typeof addr === "string") return srv.close(() => reject(new Error("No port")));
      srv.close((err?: Error) => (err ? reject(err) : resolve(addr.port)));
    });
  });
}

async function waitForHealth(baseUrl: string, timeoutMs = 20_000): Promise<void> {
  await expect
    .poll(
      async () => {
        try {
          const res = await fetch(`${baseUrl}/`);
          return res.ok;
        } catch {
          return false;
        }
      },
      { timeout: timeoutMs, intervals: [150] }
    )
    .toBe(true);
}

test.describe("W-P1 Web Canvas & Server Parity E2E", () => {
  test("W-P1-1/2/3/5: welcome canvases, catalog drop, annotation resize, description, outline, findings/pricing/simulation/zip", async ({
    page
  }) => {
    test.setTimeout(90_000);
    const pageErrors: string[] = [];
    page.on("pageerror", (err) => pageErrors.push(err.message));

    await page.goto("/");
    await expect(page.locator("header")).toBeVisible();
    await expect(page.getByTestId("architecture-canvas")).toBeVisible();
    await expect(page.locator(".react-flow__pane")).toBeVisible();
    await expect(page.getByTestId("page-tabs-bar")).toBeVisible();

    // 1. Sample Picker -> Return Home (blank canvas) -> Create Blank via My Canvases -> Reopen
    await page.getByRole("button", { name: /Templates/i }).click();
    await page.getByRole("button", { name: /3-Tier HA Web App/i }).click();
    await expect(page.locator(".react-flow__node-awsService").first()).toBeVisible();

    await page.getByRole("button", { name: "prompt2aws Home" }).click();
    await expect(page.getByTestId("architecture-canvas")).toBeVisible();
    await expect(page.locator(".react-flow__node-awsService")).toHaveCount(0);
    await expect(page).toHaveURL(/\/home$/);
    await expect(page.getByTestId("page-tabs-bar")).toBeVisible();

    await page.getByRole("button", { name: "Active architecture document" }).click();
    await page.getByRole("button", { name: /^New$/i }).click();
    await expect(page.getByTestId("status-banner")).toContainText("Created blank project");

    await page.getByRole("button", { name: "prompt2aws Home" }).click();
    await expect(page.getByTestId("architecture-canvas")).toBeVisible();
    await page.getByRole("button", { name: "Active architecture document" }).click();
    await page.getByRole("button", { name: /My AWS Architecture/i }).first().click();
    await expect(page.locator(".react-flow__node-awsContainer").first()).toBeVisible();

    // 2. Load ha_three_tier via Sample Picker from toolbar for VPC/Subnet/Findings/Pricing/Simulation
    await page.getByRole("button", { name: /Templates/i }).click();
    await page.getByRole("button", { name: /3-Tier HA Web App/i }).click();
    await expect(page.locator(".react-flow__node-awsService").first()).toBeVisible();

    // 3. Catalog drag-drop directly onto VPC container
    await page.getByTestId("dock-panel").click();
    await page.getByTestId("panel-menu-catalog").click();
    await page.getByPlaceholder("Search EC2, Lambda, RDS, S3...").fill("Lambda");
    const lambdaRow = page.locator('[data-testid^="catalog-row-"]').filter({ hasText: /Lambda/i }).first();
    await expect(lambdaRow).toBeVisible();
    const vpcNode = page.locator(".react-flow__node-awsContainer").nth(1);
    const vpcBox = await vpcNode.boundingBox();
    expect(vpcBox).not.toBeNull();
    if (vpcBox) {
      await lambdaRow.dragTo(vpcNode, { force: true, targetPosition: { x: 40, y: 40 } });
      await expect(page.getByTestId("status-banner")).toContainText(/Added/i);
    }
    await page.getByTestId("dock-panel").click();
    await page.getByTestId("panel-menu-catalog").click();

    // 4. Annotation add + resize via NodeResizer
    await page.getByTestId("dock-panel").click();
    await page.getByTestId("dock-add-annotation").click();
    await page.getByTestId("add-annotation-note").click();
    const annNode = page.locator(".react-flow__node-awsAnnotation").first();
    await expect(annNode).toBeVisible();
    await annNode.click();
    const annResize = annNode.locator(".react-flow__resize-control.handle.bottom.right");
    await expect(annResize).toBeVisible();
    const annBox = await annResize.boundingBox();
    if (annBox) {
      await page.mouse.move(annBox.x + annBox.width / 2, annBox.y + annBox.height / 2);
      await page.mouse.down();
      await page.mouse.move(annBox.x + 80, annBox.y + 40, { steps: 6 });
      await page.mouse.up();
      await expect(page.getByTestId("status-banner")).toContainText(/Saved position|Pinned/i);
    }

    // 5. Select a service node, edit metadata.description, close/reopen Inspector
    const svcNode = page.locator(".react-flow__node-awsService").first();
    await svcNode.click();
    const descInput = page.getByTestId("metadata-description-input");
    await expect(descInput).toBeVisible();
    await descInput.fill("E2E W-P1 node note");
    await descInput.blur();
    await expect(page.getByTestId("status-banner")).toContainText(/Saved changes to/i);

    await page.getByRole("button", { name: "Close inspector" }).click();
    await expect(descInput).toBeHidden();
    await svcNode.click();
    await expect(descInput).toHaveValue("E2E W-P1 node note");

    // 6. Outline search + focus pan
    await page.getByTestId("dock-panel").click();
    await page.getByTestId("panel-menu-outline").click();
    await page.getByTestId("outline-search-input").fill("ALB");
    const outlineBtn = page.locator('[data-testid^="outline-node-"]').first();
    await expect(outlineBtn).toBeVisible();
    await outlineBtn.click();
    await page.getByTestId("dock-panel").click();
    await page.getByTestId("panel-menu-outline").click();

    // 7. Findings filters + BudgetEstimateBanner + Highlight -> Clear Highlighted Nodes pill
    await page.getByTestId("workbench-tools-trigger").click();
    await page.getByRole("menuitem", { name: /^Findings/i }).click();
    await expect(page.getByTestId("findings-filter-bar")).toBeVisible();
    await page.getByLabel("Budget ($/mo)").fill("1");
    await expect(page.getByTestId("budget-estimate-banner")).toContainText("Offline Estimate Threshold");
    await expect(page.getByTestId("budget-estimate-banner")).toContainText("not an AWS billing or account spend limit");

    const highlightBtn = page.getByRole("button", { name: /Highlight \(\d+\)/i }).first();
    if (await highlightBtn.isVisible()) {
      await highlightBtn.click();
      const clearPill = page.getByRole("button", { name: /Clear Highlighted Nodes/i });
      await expect(clearPill).toBeVisible();
      await clearPill.click();
      await expect(clearPill).toBeHidden();
    }

    // 8. Terraform Download All Files (ZIP) -> /iac/bundle.zip
    await page.getByTestId("workbench-tools-trigger").click();
    await page.getByRole("menuitem", { name: /^Terraform/i }).click();
    const zipRespPromise = page.waitForResponse((res) => res.url().includes("/iac/bundle.zip") && res.status() === 200);
    await page.getByRole("button", { name: /Download All Files \(ZIP\)/i }).click();
    const zipResp = await zipRespPromise;
    expect(zipResp.headers()["content-type"]).toContain("application/zip");

    // 9. Pricing batch Save All Pricing Edits + CSV export + budget UI
    await page.getByTestId("workbench-tools-trigger").click();
    await page.getByRole("menuitem", { name: /^Pricing/i }).click();
    await page.getByTestId("pricing-budget-input").fill("10");
    await expect(page.getByTestId("budget-estimate-banner")).toBeVisible();
    const qtyInputs = page.locator('[data-testid^="pricing-qty-"]');
    await expect(qtyInputs.first()).toBeVisible();
    await qtyInputs.nth(0).fill("3");
    await qtyInputs.nth(1).fill("2");
    await page.getByTestId("pricing-save-all-btn").click();
    await expect(page.getByText(/Saved pricing for/i)).toBeVisible();
    const dlPromise = page.waitForEvent("download");
    await page.getByTestId("pricing-export-csv-btn").click();
    const csvDl = await dlPromise;
    expect(csvDl.suggestedFilename()).toContain(".pricing.csv");

    // 10. Simulation traces table
    await page.getByTestId("workbench-tools-trigger").click();
    await page.getByRole("menuitem", { name: /^Simulation/i }).click();
    await page.getByRole("button", { name: /Run Bounded Simulation/i }).click();
    await expect(page.getByTestId("simulation-node-stats-table")).toBeVisible();
    await expect(page.getByTestId("simulation-traces-table")).toBeVisible();

    expect(pageErrors).toEqual([]);
  });

  test("G1: Findings checklist opens posture editor and clears an Unknown after explicit confirmation", async ({ page }) => {
    const pageErrors: string[] = [];
    page.on("pageerror", (err) => pageErrors.push(err.message));

    await page.goto("/");
    await expect(page.locator("header")).toBeVisible();
    await page.getByRole("button", { name: /Templates/i }).click();
    await page.getByRole("button", { name: /3-Tier HA Web App/i }).click();
    await expect(page.locator(".react-flow__node-awsService").first()).toBeVisible();
    await page.getByRole("button", { name: /Save Copy/i }).click();
    await expect(page.getByTestId("status-banner")).toContainText("Saved persistent copy");

    await page.getByTestId("workbench-tools-trigger").click();
    await page.getByRole("menuitem", { name: /^Findings/i }).click();
    await page.getByTestId("findings-tab-checklist").click();
    const s3Finding = page.locator("[data-testid^='finding-card-']").filter({ hasText: "SEC-S3-PUBLIC-001" });
    await expect(s3Finding).toBeVisible();
    await s3Finding.getByTestId(/finding-set-posture-/).click();

    const posture = page.getByTestId("node-posture-section");
    await expect(posture).toBeVisible();
    const publicAccessBlock = page.getByTestId("posture-field-public_access_block");
    await expect(publicAccessBlock).toBeVisible();
    await publicAccessBlock.selectOption("true");
    await expect(page.getByTestId("status-banner")).toContainText(/Saved changes to/i);

    await page.getByTestId("workbench-tools-trigger").click();
    await page.getByRole("menuitem", { name: /^Findings/i }).click();
    await page.getByTestId("findings-tab-checklist").click();
    await expect(page.locator("[data-testid^='finding-card-']").filter({ hasText: "SEC-S3-PUBLIC-001" })).toHaveCount(0);
    expect(pageErrors).toEqual([]);
  });

  test("G2: live governance preview returns source statuses without a backend 500", async ({ page }) => {
    test.setTimeout(120_000);
    const pageErrors: string[] = [];
    page.on("pageerror", (err) => pageErrors.push(err.message));

    await page.goto("/");
    await page.getByRole("button", { name: /Templates/i }).click();
    await page.getByRole("button", { name: /3-Tier HA Web App/i }).click();
    await expect(page.locator(".react-flow__node-awsService").first()).toBeVisible();
    await page.getByRole("button", { name: /Save Copy/i }).click();
    await expect(page.getByTestId("status-banner")).toContainText("Saved persistent copy");

    await page.getByTestId("workbench-tools-trigger").click();
    await page.getByRole("menuitem", { name: /^Findings/i }).click();
    const panel = page.getByTestId("aws-live-governance-panel");
    await expect(panel).toBeVisible();
    await panel.getByTestId("aws-live-toggle-btn").click();
    await panel.getByTestId("aws-live-run-review").click();

    for (const source of ["securityhub", "config", "wa_tool"]) {
      await expect(panel.getByTestId(`aws-live-source-${source}`)).toBeVisible({ timeout: 30_000 });
    }
    await expect(panel.getByRole("alert")).toHaveCount(0);
    expect(pageErrors).toEqual([]);
  });

  test("P1/P2: Pricing workload preset, formula breakdown, and What-If recalculate", async ({ page }) => {
    test.setTimeout(90_000);
    const pageErrors: string[] = [];
    page.on("pageerror", (err) => pageErrors.push(err.message));

    await page.goto("/");
    await expect(page.locator("header")).toBeVisible();
    await page.getByRole("button", { name: /Templates/i }).click();
    await page.getByRole("button", { name: /3-Tier HA Web App/i }).click();
    await expect(page.locator(".react-flow__node-awsService").first()).toBeVisible();

    await page.getByTestId("workbench-tools-trigger").click();
    await page.getByRole("menuitem", { name: /^Pricing/i }).click();
    await expect(page.locator('[data-testid^="pricing-basis-"]').first()).toBeVisible();
    const estCard = page.locator(".p2a-card").filter({ hasText: /Estimated Monthly/i }).first();
    await expect(estCard).toBeVisible();
    const prodText = (await estCard.innerText()).replace(/[^0-9.]/g, "");
    const prodVal = Number(prodText);
    expect(Number.isFinite(prodVal) && prodVal > 0).toBe(true);

    // Switch workload preset to Dev / MVP -> estimated monthly cost must decrease
    await page.getByTestId("pricing-workload-select").selectOption("dev_mvp");
    await expect(estCard).not.toContainText(`$${prodVal.toFixed(2)}`);
    const devText = (await estCard.innerText()).replace(/[^0-9.]/g, "");
    const devVal = Number(devText);
    expect(devVal).toBeLessThan(prodVal);

    // Edit quantity and run What-If on offline mode
    const qtyInput = page.locator('[data-testid^="pricing-qty-"]').first();
    const nextQty = (await qtyInput.inputValue()) === "3" ? "4" : "3";
    await qtyInput.fill(nextQty);
    await page.getByTestId("pricing-recalc-btn").click();
    await expect(page.getByTestId("pricing-whatif-badge")).toBeVisible();

    // Switch to Live AWS mode -> profile selector and Force Refresh button render
    await page.getByTestId("pricing-mode-toggle").selectOption("live");
    await expect(page.getByTestId("pricing-profile-select")).toBeVisible();
    await expect(page.getByTestId("pricing-force-refresh-btn")).toBeVisible();
    expect(pageErrors).toEqual([]);
  });

  test("W-P1-4: --doc and --print-url print loopback deep-link to stderr and open doc directly", async ({ page }) => {
    const serverBin = resolveServerBinary();
    const tmpDir = fs.mkdtempSync(path.join(os.tmpdir(), "p2a-wp1-e2e-"));
    const dbPath = path.join(tmpDir, "wp1.sqlite");

    const startSrv = async (extraArgs: string[]) => {
      const port = await allocateFreePort();
      let stderrOut = "";
      let resolvePrintedUrl: ((url: string) => void) | null = null;
      const printedUrlPromise = new Promise<string>((resolve) => {
        resolvePrintedUrl = resolve;
      });
      const child: ChildProcess = spawn(
        serverBin,
        ["--host", "127.0.0.1", "--port", String(port), "--auto-port", "--workspace", repoRoot, "--db", dbPath, "--web-dir", distDir, ...extraArgs],
        { cwd: repoRoot, stdio: ["ignore", "pipe", "pipe"] }
      );
      const exited = new Promise<void>((resolve) => {
        child.once("exit", () => resolve());
      });
      child.stderr?.on("data", (c: Buffer) => {
        stderrOut += c.toString("utf8");
        if (resolvePrintedUrl) {
          const m = stderrOut.match(/http:\/\/127\.0\.0\.1:\d+\/#doc=[^\s]+/);
          if (m) {
            const resolved = m[0];
            resolvePrintedUrl(resolved);
            resolvePrintedUrl = null;
          }
        }
      });
      const stop = async () => {
        if (child.exitCode !== null || child.signalCode !== null) return;
        const killTimer = new Promise<void>((resolve) => {
          AbortSignal.timeout(3_000).addEventListener(
            "abort",
            () => {
              if (child.exitCode === null && child.signalCode === null) {
                child.kill("SIGKILL");
              }
              resolve();
            },
            { once: true }
          );
        });
        child.kill("SIGTERM");
        await Promise.race([exited, killTimer]);
      };
      return { port, getStderr: () => stderrOut, printedUrlPromise, exited, stop };
    };

    // 1. Seed a persistent canvas into dbPath via normal UI flow.
    let savedDocId = "";
    const seed = await startSrv([]);
    try {
      await waitForHealth(`http://127.0.0.1:${seed.port}`);
      await page.goto(`http://127.0.0.1:${seed.port}/`);
      await expect(page.getByTestId("architecture-canvas")).toBeVisible();
      await page.getByRole("button", { name: "Active architecture document" }).click();
      await page.getByRole("button", { name: /^New$/i }).click();
      await expect(page.getByTestId("status-banner")).toContainText("Created blank project");
      savedDocId = await page.evaluate(() => {
        const p = window.location.pathname.match(/^\/docs\/([^/]+)/);
        if (p) return decodeURIComponent(p[1]);
        const m = window.location.hash.match(/(?:^#|&)doc=([^&]+)/);
        return m ? decodeURIComponent(m[1]) : "";
      });
      expect(savedDocId).toBeTruthy();
    } finally {
      await seed.stop();
    }

    // 2. Restart server with --doc <savedDocId> --print-url and verify deep-link opens doc directly.
    const deep = await startSrv(["--doc", savedDocId, "--print-url"]);
    try {
      const printedUrl = await Promise.race([
        deep.printedUrlPromise,
        deep.exited.then(() => {
          throw new Error(`Server exited without printing deep-link URL. stderr:\n${deep.getStderr()}`);
        })
      ]);
      const expectedSuffix = `/#doc=${encodeURIComponent(savedDocId)}`;
      expect(printedUrl).toContain(expectedSuffix);
      await waitForHealth(new URL(printedUrl).origin);

      await page.goto(printedUrl);
      await expect(page.locator("header")).toBeVisible();
      await expect(page.locator(".react-flow__node-awsContainer").first()).toBeVisible();
      await expect
        .poll(() => page.evaluate(() => window.location.pathname))
        .toBe(`/docs/${encodeURIComponent(savedDocId)}`);

      // Switching to a Workbench tab updates the URL path; reload keeps the tab; Back returns to Canvas.
      await page.getByTestId("workbench-tools-trigger").click();
      await page.getByRole("menuitem", { name: /^Findings/i }).click();
      await expect(page.getByText("AWS Well-Architected & Security/Cost Guardrails")).toBeVisible();
      await expect
        .poll(() => page.evaluate(() => window.location.pathname))
        .toBe(`/docs/${encodeURIComponent(savedDocId)}/findings`);

      await page.reload();
      await expect(page.getByText("AWS Well-Architected & Security/Cost Guardrails")).toBeVisible();
      await expect
        .poll(() => page.evaluate(() => window.location.pathname))
        .toBe(`/docs/${encodeURIComponent(savedDocId)}/findings`);

      await page.goBack();
      await expect(page.locator(".react-flow__node-awsContainer").first()).toBeVisible();
      await expect
        .poll(() => page.evaluate(() => window.location.pathname))
        .toBe(`/docs/${encodeURIComponent(savedDocId)}`);
    } finally {
      await deep.stop();
      fs.rmSync(tmpDir, { recursive: true, force: true });
    }
  });
});
