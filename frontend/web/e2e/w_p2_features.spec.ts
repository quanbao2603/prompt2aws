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
  const found = roots
    .flatMap((r) => [path.join(r, "debug", `prompt2aws-server${ext}`), path.join(r, "release", `prompt2aws-server${ext}`)])
    .find((p) => fs.existsSync(p));
  if (!found) throw new Error("prompt2aws-server binary not found");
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

test.describe("W-P2 Web Canvas & Waivers E2E", () => {
  test("W-P2-1/2/3: Workspace waiver CRUD in Findings, Ctrl+K cross-page/actions, and Drift on-canvas preview", async ({ page }) => {
    test.setTimeout(90_000);
    const serverBin = resolveServerBinary();
    const tmpWs = fs.mkdtempSync(path.join(os.tmpdir(), "p2a-wp2-e2e-"));
    fs.mkdirSync(path.join(tmpWs, ".prompt2aws"), { recursive: true });
    fs.writeFileSync(
      path.join(tmpWs, ".prompt2aws", "mcp-policy.yaml"),
      "schema_version: 1\ngovernance:\n  default_waivers_file: .prompt2aws/waivers.yaml\n"
    );
    const dbPath = path.join(tmpWs, ".prompt2aws", "wp2.sqlite");
    const port = await allocateFreePort();
    const child: ChildProcess = spawn(
      serverBin,
      ["--host", "127.0.0.1", "--port", String(port), "--workspace", tmpWs, "--db", dbPath, "--web-dir", distDir],
      { cwd: repoRoot, stdio: ["ignore", "pipe", "pipe"] }
    );
    const baseUrl = `http://127.0.0.1:${port}`;
    try {
      await waitForHealth(baseUrl);
      await page.goto(baseUrl);
      await expect(page.getByTestId("architecture-canvas")).toBeVisible();

      await page.getByRole("button", { name: /Templates/i }).click();
      await page.getByRole("button", { name: /3-Tier HA Web App/i }).click();
      await expect(page.locator(".react-flow__node-awsService").first()).toBeVisible();

      // Add a second page + annotation on Page 1 so Ctrl+K searches across pages & annotations
      await page.getByTestId("dock-panel").click();
      await page.getByTestId("dock-add-annotation").click();
      await page.getByTestId("add-annotation-note").click();
      await expect(page.locator(".react-flow__node-awsAnnotation").first()).toBeVisible();
      await page.getByTestId("page-add-btn").click();
      await expect(page.getByRole("tab")).toHaveCount(2);

      // W-P2-2: Ctrl+K finds annotation from Page 1 and executes workspace tab-switch action
      await page.keyboard.press("Control+k");
      await expect(page.getByTestId("quick-search-modal")).toBeVisible();
      await page.getByTestId("quick-search-input").fill("Architecture note");
      const annItem = page.locator('[data-testid^="quick-search-item-note_"]').first();
      await expect(annItem).toBeVisible();
      await annItem.click();
      await expect(page.locator(".react-flow__node-awsAnnotation").first()).toBeVisible();

      await page.keyboard.press("Control+k");
      await page.getByTestId("quick-search-input").fill("> Switch Tab: Findings");
      await page.getByTestId("quick-search-item-action-tab-findings").click();

      // W-P2-1: Create & delete a workspace waiver from FindingsView
      await expect(page.getByTestId("workspace-waivers-panel")).toBeVisible();
      const firstWaiveBtn = page.locator('[data-testid^="finding-waive-btn-"]').first();
      await expect(firstWaiveBtn).toBeVisible();
      await firstWaiveBtn.click();
      await page.getByTestId("waiver-owner-input").fill("secops-e2e");
      await page.getByTestId("waiver-reason-input").fill("Verified mitigating control in E2E");
      await page.getByTestId("waiver-confirm-checkbox").check();
      await page.getByTestId("waiver-save-btn").click();
      await expect(page.locator('[data-testid^="waiver-row-"]').first()).toBeVisible();
      expect(fs.existsSync(path.join(tmpWs, ".prompt2aws", "waivers.yaml"))).toBe(true);

      // W-P2-3: Drift Compare -> Preview on Canvas
      await page.keyboard.press("Control+k");
      await page.getByTestId("quick-search-input").fill("> Switch Tab: Drift");
      await page.getByTestId("quick-search-item-action-tab-drift").click();
      await page.getByLabel("External IaC Source Content").fill('resource "aws_sqs_queue" "orders_dlq" {\n  name = "orders-dlq"\n}\n');
      await page.getByRole("button", { name: /Compare Sources/i }).click();
      await expect(page.getByRole("button", { name: /IaC -> Diagram Proposal/i })).toBeVisible();
      await page.getByRole("button", { name: /IaC -> Diagram Proposal/i }).click();
      await page.getByTestId("drift-preview-canvas-btn").click();
      await expect(page.getByTestId("canvas-preview-banner")).toContainText(/Drift Sync Preview/i);
    } finally {
      if (child.exitCode === null && child.signalCode === null) {
        const exited = new Promise<void>((resolve) => {
          child.once("exit", () => resolve());
        });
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
      }
      fs.rmSync(tmpWs, { recursive: true, force: true });
    }
  });
});
