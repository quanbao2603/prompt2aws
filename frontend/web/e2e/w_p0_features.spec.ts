import { spawn, type ChildProcess } from "node:child_process";
import fs from "node:fs";
import net from "node:net";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { expect, test } from "@playwright/test";
import { enableE2eOfflineMockModel } from "./aiMockHelper";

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
  const targetRoots = cargoTargetDir
    ? [cargoTargetDir, path.join(repoRoot, "target")]
    : [path.join(repoRoot, "target")];
  const candidates = targetRoots.flatMap((root) => [
    path.join(root, "debug", `prompt2aws-server${ext}`),
    path.join(root, "release", `prompt2aws-server${ext}`)
  ]);
  const found = candidates.find((p) => fs.existsSync(p));
  if (!found) {
    throw new Error(`prompt2aws-server binary not found in:\n${candidates.join("\n")}`);
  }
  return found;
}

async function allocateFreePort(): Promise<number> {
  return new Promise<number>((resolve, reject) => {
    const server = net.createServer();
    server.unref();
    server.on("error", reject);
    server.listen(0, "127.0.0.1", () => {
      const addr = server.address();
      if (!addr || typeof addr === "string") {
        server.close(() => reject(new Error("Failed to allocate port")));
        return;
      }
      const { port } = addr;
      server.close((err?: Error) => (err ? reject(err) : resolve(port)));
    });
  });
}

async function waitForReady(
  baseUrl: string,
  timeoutMs = 20_000,
  child?: ChildProcess,
  getDiagnostics?: () => string
): Promise<void> {
  let exitedDiag: string | null = null;
  await expect
    .poll(
      async () => {
        if (child && (child.exitCode !== null || child.signalCode !== null)) {
          const diag = getDiagnostics ? `\n${getDiagnostics()}` : "";
          exitedDiag = `Server exited before becoming ready at ${baseUrl}/ (exitCode=${child.exitCode}, signal=${child.signalCode})${diag}`;
          return true;
        }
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
  if (exitedDiag) {
    const diag = getDiagnostics ? `\n${getDiagnostics()}` : "";
    throw new Error(`${exitedDiag}${diag}`);
  }
}

test.describe("W-P0 Web Canvas & Server End-to-End", () => {
  test("W-P0-1 + W-P0-6 + W-P0-7: deep-link #proposal + hashchange, 1-req Ctrl+Z preserves camera, Ask leaves toolbar unlocked", async ({
    page
  }) => {
    const pageErrors: string[] = [];
    page.on("pageerror", (err) => pageErrors.push(err.message));

    await enableE2eOfflineMockModel(page);
    await page.goto("/");
    await expect(page.locator("header")).toBeVisible();
    await page.getByRole("button", { name: /Templates/i }).click();
    await page.getByRole("button", { name: /\+ New Blank Canvas/i }).click();
    await expect(page.getByTestId("status-banner")).toContainText("Created blank project");

    const docId = await page.evaluate(() => {
      const p = window.location.pathname.match(/^\/docs\/([^/]+)/);
      if (p) return decodeURIComponent(p[1]);
      const m = window.location.hash.match(/(?:^#|&)doc=([^&]+)/);
      return m ? decodeURIComponent(m[1]) : "";
    });
    expect(docId).toBeTruthy();

    // W-P0-6: Add element, zoom/pan slightly, then Ctrl+Z -> 1-request undo preserves camera transform.
    await page.getByTestId("dock-panel").click();
    await page.getByTestId("panel-menu-catalog").click();
    await page.getByPlaceholder("Search EC2, Lambda, RDS, S3...").fill("Amplify");
    await page.getByRole("button", { name: /Add AWS Amplify to canvas/i }).click();
    await expect(page.locator(".react-flow__node-awsService").first()).toBeVisible();
    await page.getByTestId("dock-panel").click();
    await page.getByTestId("panel-menu-catalog").click();

    const viewport = page.locator(".react-flow__viewport");
    await page.locator(".react-flow__pane").hover();
    await page.mouse.wheel(0, -180);
    await page.waitForTimeout(150);
    const transformBeforeUndo = await viewport.evaluate((el) => el.style.transform);

    let layoutCallsOnUndo = 0;
    page.on("request", (req) => {
      if (req.url().includes("/layout")) layoutCallsOnUndo += 1;
    });
    await page.keyboard.press("Control+z");
    await expect(page.getByTestId("status-banner")).toContainText("Undid to revision");
    expect(layoutCallsOnUndo).toBe(0);
    const transformAfterUndo = await viewport.evaluate((el) => el.style.transform);
    expect(transformAfterUndo).toBe(transformBeforeUndo);

    // W-P0-7: Delayed Ask mode keeps global toolbar unlocked.
    let releaseAsk!: () => void;
    const askGate = new Promise<void>((resolve) => {
      releaseAsk = resolve;
    });
    let askDispatched = false;
    await page.route(`**/api/v1/documents/${docId}/ai/ask`, async (route) => {
      askDispatched = true;
      await askGate;
      await route.fulfill({
        status: 200,
        contentType: "application/json",
        body: JSON.stringify({
          api_version: "1",
          request_id: "e2e-ask-1",
          document_id: docId,
          provider_id: "mock",
          model_id: "mock-v1",
          answer_markdown: "### Read-Only Summary\n- Healthy VPC",
          warnings: []
        })
      });
    });
    await page.getByTestId("dock-panel").click();
    await page.getByTestId("dock-ask-ai").click();
    const drawer = page.getByTestId("ask-ai-drawer");
    await drawer.getByLabel("Ask AI Prompt").fill("Explain this architecture");
    await drawer.getByRole("button", { name: /Ask AI Question/i }).click();
    await expect.poll(() => askDispatched, { timeout: 10_000 }).toBe(true);
    await expect(page.getByTestId("workbench-tools-trigger")).toBeEnabled();
    releaseAsk();
    await expect(drawer.getByTestId("ai-chat-history")).toContainText("Healthy VPC");

    // W-P0-1: Deep-link #doc=<id>&proposal=<pid> + hashchange opens & highlights proposal.
    const makeProposalSummary = (pid: string, summary: string) => ({
      proposal_id: pid,
      document_id: docId,
      kind: "mcp_proposal",
      status: "pending_approval",
      base_revision: 1,
      summary_redacted: summary,
      actor: "mcp-agent:e2e",
      diff: { added: 1, updated: 0, deleted: 0, patch_summary: summary }
    });
    await page.route("**/api/v1/mcp-proposals", async (route) => {
      await route.fulfill({
        status: 200,
        contentType: "application/json",
        body: JSON.stringify({
          api_version: "1",
          proposals: [
            makeProposalSummary("prop_deep_1", "First deep-linked proposal"),
            makeProposalSummary("prop_deep_2", "Second hashchange proposal")
          ]
        })
      });
    });
    await page.route("**/api/v1/mcp-proposals/*/preview", async (route) => {
      const pid = route.request().url().split("/").slice(-2)[0];
      await route.fulfill({
        status: 200,
        contentType: "application/json",
        body: JSON.stringify({
          api_version: "1",
          proposal_id: pid,
          document_id: docId,
          status: "pending_approval",
          base_revision: 1,
          diff: { added: 1, updated: 0, deleted: 0, patch_summary: `Preview ${pid}` }
        })
      });
    });

    await page.goto(`/#doc=${encodeURIComponent(docId)}&proposal=prop_deep_1`);
    const inboxModal = page.getByTestId("mcp-inbox-modal");
    await expect(inboxModal).toBeVisible();
    await expect(page.getByTestId("mcp-proposal-row-prop_deep_1")).toHaveAttribute("data-highlighted", "true");

    await page.evaluate((id) => {
      window.location.hash = `#doc=${encodeURIComponent(id)}&proposal=prop_deep_2`;
    }, docId);
    await expect(page.getByTestId("mcp-proposal-row-prop_deep_2")).toHaveAttribute("data-highlighted", "true");
    expect(pageErrors).toEqual([]);
  });

  test("W-P0-8 + M-P0-3: MCP HTTP token modal fetches lazily with no-store, rotates in RAM, never leaks token", async ({
    page
  }) => {
    const serverBin = resolveServerBinary();
    const tmpDir = fs.mkdtempSync(path.join(os.tmpdir(), "p2a-mcp-tok-e2e-"));
    const dbPath = path.join(tmpDir, "e2e.sqlite");
    const port = await allocateFreePort();
    const baseUrl = `http://127.0.0.1:${port}`;
    const envToken = "abcdef0123456789".repeat(4);

    let stderrOut = "";
    let stdoutOut = "";
    const child: ChildProcess = spawn(
      serverBin,
      [
        "--host",
        "127.0.0.1",
        "--port",
        String(port),
        "--workspace",
        tmpDir,
        "--db",
        dbPath,
        "--web-dir",
        distDir,
        "--enable-mcp-http",
        "--mcp-http-token-env",
        "P2A_E2E_MCP_TOKEN"
      ],
      {
        cwd: repoRoot,
        env: { ...process.env, P2A_E2E_MCP_TOKEN: envToken },
        stdio: ["ignore", "pipe", "pipe"]
      }
    );
    child.stdout?.on("data", (c: Buffer) => {
      stdoutOut += c.toString("utf8");
    });
    child.stderr?.on("data", (c: Buffer) => {
      stderrOut += c.toString("utf8");
    });
    const formatDiagnostics = (): string => {
      const redact = (s: string) => s.split(envToken).join("<REDACTED>");
      return `stderr:\n${redact(stderrOut.trim()) || "(empty)"}\nstdout:\n${redact(stdoutOut.trim()) || "(empty)"}`;
    };

    try {
      await waitForReady(baseUrl, 20_000, child, formatDiagnostics);

      let tokenFetchesBeforeOpen = 0;
      page.on("request", (req) => {
        if (req.url().includes("/api/v1/mcp/token")) tokenFetchesBeforeOpen += 1;
      });
      await page.goto(baseUrl);
      await expect(page.locator("header")).toBeVisible();
      expect(tokenFetchesBeforeOpen).toBe(0);

      // Verify runtime descriptor & HTML bootstrap never leak mcp_http_token
      const runtimeJsonPath = path.join(tmpDir, ".prompt2aws", "server-runtime.json");
      if (fs.existsSync(runtimeJsonPath)) {
        expect(fs.readFileSync(runtimeJsonPath, "utf8")).not.toContain(envToken);
      }
      const htmlRes = await fetch(`${baseUrl}/`);
      expect(await htmlRes.text()).not.toContain(envToken);
      expect(stdoutOut).not.toContain(envToken);
      expect(stderrOut).not.toContain(envToken);

      const tokenRespPromise = page.waitForResponse(
        (res) => res.url().endsWith("/api/v1/mcp/token") && res.request().method() === "GET"
      );
      await page.getByTestId("dock-tools").click();
      await page.getByTestId("settings-mcp-token-btn").click();
      const tokenResp = await tokenRespPromise;
      expect(tokenResp.headers()["cache-control"]).toBe("no-store");

      const modal = page.getByTestId("mcp-token-modal");
      await expect(modal).toBeVisible();
      await expect(modal.getByTestId("mcp-token-enabled-badge")).toBeVisible();
      await expect(modal.getByTestId("mcp-token-value")).toHaveValue(envToken);

      await modal.getByTestId("mcp-token-rotate-btn").click();
      await expect(modal.getByTestId("mcp-token-value")).not.toHaveValue(envToken);
      const rotatedToken = await modal.getByTestId("mcp-token-value").inputValue();
      expect(rotatedToken).toMatch(/^[0-9a-f]{64}$/);

      const storageCounts = await page.evaluate(() => ({
        local: window.localStorage.length,
        session: window.sessionStorage.length
      }));
      expect(storageCounts).toEqual({ local: 0, session: 0 });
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
      fs.rmSync(tmpDir, { recursive: true, force: true });
    }
  });
});
