import { spawn, type ChildProcess } from "node:child_process";
import fs from "node:fs";
import net from "node:net";
import os from "node:os";
import path from "node:path";
import readline from "node:readline";
import { fileURLToPath } from "node:url";
import { expect, test, type Page } from "@playwright/test";
import { enableE2eOfflineMockModel } from "./aiMockHelper";

const here = path.dirname(fileURLToPath(import.meta.url));
const webDir = path.resolve(here, "..");
const repoRoot = path.resolve(webDir, "..", "..");
const distDir = path.join(webDir, "dist");

function resolveCargoTargetDir(): string | undefined {
  const raw = process.env.CARGO_TARGET_DIR?.trim();
  if (!raw) return undefined;
  return path.isAbsolute(raw) ? raw : path.resolve(repoRoot, raw);
}

function resolveBinary(name: string): string {
  const envVar =
    name === "prompt2aws-server"
      ? "P2A_SERVER_BIN"
      : name === "prompt2aws-mcp"
        ? "P2A_MCP_BIN"
        : undefined;
  const envOverride = envVar ? process.env[envVar]?.trim() : undefined;
  if (envOverride) {
    if (!fs.existsSync(envOverride)) {
      throw new Error(`${name} binary from ${envVar} not found: ${envOverride}`);
    }
    console.info(`[e2e] resolved ${name} (${envVar}): ${envOverride}`);
    return envOverride;
  }

  const ext = process.platform === "win32" ? ".exe" : "";
  const cargoTargetDir = resolveCargoTargetDir();
  const targetRoots = cargoTargetDir
    ? [cargoTargetDir, path.join(repoRoot, "target")]
    : [path.join(repoRoot, "target")];
  const candidates = Array.from(
    new Set(
      targetRoots.flatMap((targetRoot) => [
        path.join(targetRoot, "debug", `${name}${ext}`),
        path.join(targetRoot, "release", `${name}${ext}`)
      ])
    )
  );
  const found = candidates.find((p) => fs.existsSync(p));
  if (!found) {
    throw new Error(`${name} binary not found. Checked:\n${candidates.join("\n")}`);
  }
  const source = cargoTargetDir && found.startsWith(cargoTargetDir) ? "CARGO_TARGET_DIR" : "repo-target";
  console.info(`[e2e] resolved ${name} (${source}): ${found}`);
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
        server.close(() => reject(new Error("Failed to allocate ephemeral port")));
        return;
      }
      const { port } = addr;
      server.close((err?: Error) => {
        if (err) reject(err);
        else resolve(port);
      });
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
      { timeout: timeoutMs, intervals: [200] }
    )
    .toBe(true);
}

async function openSavedAwsExample(page: Page, basePath = "/") {
  await page.goto(basePath);
  await expect(page.locator("header")).toBeVisible();
  await page.getByRole("button", { name: /Templates/i }).click();
  await page.getByRole("button", { name: /AWS Workload \(VPC \+ ALB \+ ECS \+ RDS\)/i }).click();
  await expect(page.getByTestId("status-banner")).toContainText("Loaded AWS example");
  await page.getByRole("button", { name: /Save Copy/i }).click();
  await expect(page.getByTestId("status-banner")).toContainText("Saved persistent copy");
}

async function extractDocIdFromHash(page: Page): Promise<string> {
  return page.evaluate(() => {
    const p = window.location.pathname.match(/^\/docs\/([^/]+)/);
    if (p) return decodeURIComponent(p[1]);
    const m = window.location.hash.match(/(?:^#|&)doc=([^&]+)/);
    return m ? decodeURIComponent(m[1]) : "";
  });
}

async function runMcpProposeSqsPatch(opts: {
  mcpBin: string;
  dbPath: string;
  docId: string;
}): Promise<{ proposalId: string; baseRevision: number }> {
  const child = spawn(
    opts.mcpBin,
    ["--db", opts.dbPath, "--workspace", repoRoot],
    { cwd: repoRoot, stdio: ["pipe", "pipe", "pipe"] }
  );

  const stderrChunks: string[] = [];
  child.stderr.on("data", (chunk: Buffer) => stderrChunks.push(chunk.toString("utf8")));

  const rl = readline.createInterface({ input: child.stdout });
  const pending = new Map<number, { resolve: (v: Record<string, unknown>) => void; reject: (e: Error) => void }>();

  rl.on("line", (line) => {
    const trimmed = line.trim();
    if (!trimmed) return;
    try {
      const msg = JSON.parse(trimmed) as { id?: number } & Record<string, unknown>;
      if (typeof msg.id === "number") {
        const entry = pending.get(msg.id);
        if (entry) {
          pending.delete(msg.id);
          entry.resolve(msg);
        }
      }
    } catch (err) {
      for (const entry of pending.values()) {
        entry.reject(new Error(`Invalid JSON-RPC line from MCP: ${trimmed} (${String(err)})`));
      }
      pending.clear();
    }
  });

  const sendRpc = (id: number, method: string, params?: unknown) =>
    new Promise<Record<string, unknown>>((resolve, reject) => {
      const timeoutSignal = AbortSignal.timeout(15_000);
      const onTimeout = () => {
        pending.delete(id);
        reject(new Error(`MCP RPC timeout for ${method} (stderr: ${stderrChunks.join("")})`));
      };
      timeoutSignal.addEventListener("abort", onTimeout, { once: true });
      pending.set(id, {
        resolve: (v) => {
          timeoutSignal.removeEventListener("abort", onTimeout);
          resolve(v);
        },
        reject: (e) => {
          timeoutSignal.removeEventListener("abort", onTimeout);
          reject(e);
        }
      });
      child.stdin.write(`${JSON.stringify({ jsonrpc: "2.0", id, method, params })}\n`);
    });

  try {
    const initRes = await sendRpc(1, "initialize", {
      protocolVersion: "2025-06-18",
      clientInfo: { name: "playwright-e2e-mcp", version: "1.0.0" }
    });
    if (initRes.error) {
      throw new Error(`MCP initialize error: ${JSON.stringify(initRes.error)}`);
    }
    child.stdin.write(`${JSON.stringify({ jsonrpc: "2.0", method: "notifications/initialized", params: {} })}\n`);

    const topoRes = await sendRpc(2, "tools/call", {
      name: "p2a_get_topology",
      arguments: { document_id: opts.docId }
    });
    if (topoRes.error) {
      throw new Error(`p2a_get_topology error: ${JSON.stringify(topoRes.error)}`);
    }
    const topoPayload = (topoRes.result as { structuredContent?: Record<string, unknown> })?.structuredContent;
    if (!topoPayload) {
      throw new Error(`Missing structuredContent in p2a_get_topology: ${JSON.stringify(topoRes)}`);
    }
    const pageId = String(topoPayload.page_id ?? "page_main");
    const topoFp = String(topoPayload.topology_fingerprint ?? "");
    const containers = (topoPayload.topology as { containers?: Array<{ id: string }> })?.containers ?? [];
    const parentId = containers.find((c) => c.id === "aws_cloud")?.id ?? containers[0]?.id ?? null;

    const patchJson = JSON.stringify({
      patch_kind: "topology",
      patch_version: 1,
      target_page_id: pageId,
      base_topology_fingerprint: topoFp,
      summary: "Add SQS queue via cross-process MCP WAL test",
      source: { actor: { mcp_agent: "playwright-e2e-mcp" }, request_id: "wlp3-e2e-1" },
      operations: [
        {
          op: "add_node",
          node: {
            id: "mcp_sqs_queue",
            kind: "service",
            label: "MCP SQS Queue",
            ...(parentId ? { parent: parentId } : {}),
            catalog_ref: {
              catalog_id: "aws-icons",
              entry_id: "service:application-integration:amazon-simple-queue-service",
              kind: "service",
              category: "application-integration",
              slug: "amazon-simple-queue-service"
            }
          }
        }
      ]
    });

    const proposeRes = await sendRpc(3, "tools/call", {
      name: "p2a_propose_topology_patch",
      arguments: {
        document_id: opts.docId,
        patch_json: patchJson
      }
    });
    if (proposeRes.error) {
      throw new Error(`p2a_propose_topology_patch error: ${JSON.stringify(proposeRes.error)}`);
    }
    const proposePayload = (proposeRes.result as { structuredContent?: Record<string, unknown> })?.structuredContent;
    if (!proposePayload || proposePayload.status !== "pending_approval" || proposePayload.committed !== false) {
      throw new Error(`Unexpected propose payload: ${JSON.stringify(proposeRes)}`);
    }

    await sendRpc(4, "shutdown");
    return {
      proposalId: String(proposePayload.proposal_id),
      baseRevision: Number(proposePayload.base_revision ?? 0)
    };
  } finally {
    rl.close();
    child.stdin.end();
    if (child.exitCode === null && child.signalCode === null) {
      const exited = new Promise<void>((resolve) => {
        child.once("exit", () => resolve());
      });
      const killTimer = new Promise<void>((resolve) => {
        AbortSignal.timeout(2_000).addEventListener(
          "abort",
          () => {
            if (!child.killed) child.kill();
            resolve();
          },
          { once: true }
        );
      });
      await Promise.race([exited, killTimer]);
    }
  }
}

test.describe("prompt2aws Web Local P0-P2 E2E Suite (WLP-8)", () => {
  test("WLP-1 + WLP-2: Toast + Save Copy / Duplicate / Inline Confirm Delete + Reload Persistence", async ({
    page
  }) => {
    const pageErrors: string[] = [];
    page.on("pageerror", (err) => pageErrors.push(err.message));

    await openSavedAwsExample(page);

    // 1. Verify visible ToastStack toast-item appeared on Save Copy.
    const toast = page.getByTestId("toast-item").last();
    await expect(toast).toBeVisible();
    await expect(toast).toContainText("Saved persistent copy");

    const savedTitle = await page
      .getByRole("button", { name: "Active architecture document" })
      .innerText();
    const cleanTitle = savedTitle.replace(/\s*\(r\d+\)\s*$/, "").trim();
    expect(cleanTitle.length).toBeGreaterThan(0);

    // 2. Open My Canvases -> Duplicate the saved project.
    await page.getByRole("button", { name: "Active architecture document" }).click();
    await expect(page.getByText("My Canvases")).toBeVisible();
    await page.getByRole("button", { name: new RegExp(`Duplicate ${cleanTitle.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")}`) }).first().click();

    await expect(page.getByTestId("status-banner")).toContainText("Saved persistent copy");
    await expect(page.getByTestId("toast-item").last()).toContainText("Saved persistent copy");

    const duplicatedDocId = await extractDocIdFromHash(page);
    expect(duplicatedDocId).toBeTruthy();

    // 3. Open My Canvases -> Delete the duplicated canvas via inline confirmation row (zero window.confirm).
    let dialogTriggered = false;
    page.on("dialog", () => {
      dialogTriggered = true;
    });

    await page.getByRole("button", { name: "Active architecture document" }).click();
    const dupTitleRaw = await page
      .getByRole("button", { name: "Active architecture document" })
      .innerText();
    const dupCleanTitle = dupTitleRaw.replace(/\s*\(r\d+\)\s*$/, "").trim();

    await page.getByRole("button", { name: `Delete ${dupCleanTitle}` }).first().click();
    const confirmGroup = page.getByRole("group", { name: `Confirm delete ${dupCleanTitle}` });
    await expect(confirmGroup).toBeVisible();
    await confirmGroup.getByRole("button", { name: "Confirm Delete" }).click();

    await expect(page.getByTestId("status-banner")).toContainText(`Deleted canvas "${dupCleanTitle}"`);
    await expect(page.getByTestId("toast-item").last()).toContainText(`Deleted canvas "${dupCleanTitle}"`);
    expect(dialogTriggered).toBe(false);

    // 4. Reload browser and confirm deleted canvas is gone from My Canvases while original remains.
    await page.reload();
    await expect(page.locator("header")).toBeVisible();
    await page.getByRole("button", { name: "Active architecture document" }).click();
    await expect(page.getByText("My Canvases")).toBeVisible();
    await expect(page.getByRole("button", { name: `Delete ${dupCleanTitle}` })).toHaveCount(0);
    await expect(page.getByRole("button", { name: `Delete ${cleanTitle}` }).first()).toBeVisible();
    expect(pageErrors).toEqual([]);
  });

  test("WLP-3: Cross-process MCP Proposal -> WAL SSE Sync -> MCP Inbox -> Preview -> Approve & Commit", async ({
    page
  }) => {
    const pageErrors: string[] = [];
    page.on("pageerror", (err) => pageErrors.push(err.message));

    const serverBin = resolveBinary("prompt2aws-server");
    const mcpBin = resolveBinary("prompt2aws-mcp");
    const tmpDir = fs.mkdtempSync(path.join(os.tmpdir(), "p2a-wlp3-e2e-"));
    const dbPath = path.join(tmpDir, "wal-sync.sqlite");
    const envPort = process.env.P2A_WLP3_PORT?.trim();
    const port = envPort && envPort.length > 0 ? envPort : String(await allocateFreePort());
    const baseUrl = `http://127.0.0.1:${port}`;

    let serverChild: ChildProcess | null = null;
    try {
      serverChild = spawn(
        serverBin,
        [
          "--host",
          "127.0.0.1",
          "--port",
          port,
          "--workspace",
          repoRoot,
          "--db",
          dbPath,
          "--web-dir",
          distDir
        ],
        { cwd: repoRoot, stdio: "ignore" }
      );
      await waitForHealth(baseUrl);

      // 1. Open page on isolated server and create a saved user canvas.
      await openSavedAwsExample(page, `${baseUrl}/`);
      const docId = await extractDocIdFromHash(page);
      expect(docId).toBeTruthy();

      const main = page.locator("main[aria-label='Architecture Workspace']");
      const revBefore = Number(await main.getAttribute("data-document-revision"));

      // Allow the WAL watcher's first 2.5s baseline poll to settle while SSE is connected.
      await new Promise<void>((resolve) => {
        AbortSignal.timeout(3_000).addEventListener("abort", () => resolve(), { once: true });
      });

      // 2. Spawn prompt2aws-mcp against the exact same SQLite DB and propose a patch.
      const { proposalId } = await runMcpProposeSqsPatch({ mcpBin, dbPath, docId });
      expect(proposalId).toBeTruthy();

      // 3. Verify cross-process SQLite WAL SSE sync updates the MCP Inbox badge on the left dock Setting button.
      await expect(page.getByTestId("dock-tools-mcp-badge")).toHaveText("1", {
        timeout: 15_000
      });
      await page.getByTestId("dock-tools").click();
      const inboxBtn = page.getByTestId("mcp-inbox-button");
      await expect(inboxBtn).toHaveAttribute("aria-label", "MCP Approval Inbox (1 pending)");

      // 4. Open MCP Inbox -> click Preview on Canvas -> verify preview banner -> Approve & Commit.
      await inboxBtn.click();
      const inboxModal = page.getByTestId("mcp-inbox-modal");
      await expect(inboxModal).toBeVisible();
      const row = page.getByTestId(`mcp-proposal-row-${proposalId}`);
      await expect(row).toBeVisible();

      await row.getByRole("button", { name: /Preview on Canvas/i }).click();
      const previewBanner = page.getByTestId("canvas-preview-banner");
      await expect(previewBanner).toBeVisible();
      await expect(page.locator("[data-preview-badge='added']").first()).toBeVisible();
      await expect(page.locator(".react-flow__node[data-id='mcp_sqs_queue']")).toBeVisible();

      await previewBanner.getByRole("button", { name: /Approve & Commit/i }).click();
      await expect(previewBanner).toHaveCount(0);
      await expect(page.getByTestId("status-banner")).toContainText(`Approved & committed proposal "${proposalId}"`);

      // 5. Verify revision incremented and new SQS node persists on canvas.
      const revAfter = Number(await main.getAttribute("data-document-revision"));
      expect(revAfter).toBeGreaterThan(revBefore);
      await expect(page.locator(".react-flow__node[data-id='mcp_sqs_queue']")).toBeVisible();
      expect(pageErrors).toEqual([]);
    } finally {
      if (serverChild && serverChild.exitCode === null && serverChild.signalCode === null) {
        const exited = new Promise<void>((resolve) => {
          serverChild?.once("exit", () => resolve());
        });
        const killTimer = new Promise<void>((resolve) => {
          AbortSignal.timeout(2_000).addEventListener(
            "abort",
            () => {
              serverChild?.kill();
              resolve();
            },
            { once: true }
          );
        });
        serverChild.kill();
        await Promise.race([exited, killTimer]);
      }
      try {
        fs.rmSync(tmpDir, { recursive: true, force: true });
      } catch {
        // Best-effort temp cleanup on Windows.
      }
    }
  });

  test("WLP-4: Export .p2a.yaml, Multi-Page Draw.io, svg_zip + Direct .tf Import Preview -> Approve & Create Canvas", async ({
    page
  }) => {
    const pageErrors: string[] = [];
    page.on("pageerror", (err) => pageErrors.push(err.message));

    await openSavedAwsExample(page);

    // 1. Add Page 2 and place an AWS Lambda node on Page 2 so both pages render cleanly.
    await page.getByTestId("page-add-btn").click();
    await expect(page.getByTestId("page-tabs-bar").locator("[role='tab']")).toHaveCount(2);
    await page.getByTestId("dock-panel").click();
    await page.getByTestId("panel-menu-catalog").click();
    await page.getByRole("button", { name: /^Services$/ }).click();
    await page.getByPlaceholder("Search EC2, Lambda, RDS, S3...").fill("Lambda");
    await page.getByRole("button", { name: /Add AWS Lambda to canvas/i }).first().click();
    await expect(page.getByTestId("status-banner")).toContainText('Added AWS service "AWS Lambda"');
    await page.getByTestId("dock-panel").click();
    await page.getByTestId("panel-menu-catalog").click();

    // 2. Export Canonical YAML (.p2a.yaml).
    await page.getByRole("button", { name: /^Export$/i }).click();
    const yamlDownloadPromise = page.waitForEvent("download");
    await page.getByRole("button", { name: /Canonical YAML \(\.p2a\.yaml\)/i }).click();
    const yamlDownload = await yamlDownloadPromise;
    expect(yamlDownload.suggestedFilename()).toMatch(/\.p2a\.yaml$/);
    const yamlPath = await yamlDownload.path();
    expect(yamlPath).toBeTruthy();
    if (yamlPath) {
      const yamlText = fs.readFileSync(yamlPath, "utf8");
      expect(yamlText).toContain("schema_version");
      expect(yamlText).toContain("pages:");
    }

    // 3. Export Draw.io (All Pages).
    await page.getByRole("button", { name: /^Export$/i }).click();
    const drawioAllPromise = page.waitForEvent("download");
    await page.getByRole("button", { name: /Draw\.io \(All Pages\)/i }).click();
    const drawioAll = await drawioAllPromise;
    expect(drawioAll.suggestedFilename()).toMatch(/\.drawio$/);
    const drawioPath = await drawioAll.path();
    expect(drawioPath).toBeTruthy();
    if (drawioPath) {
      const xmlText = fs.readFileSync(drawioPath, "utf8");
      expect(xmlText).toContain("<mxfile");
      const diagramCount = (xmlText.match(/<diagram\b/g) ?? []).length;
      expect(diagramCount).toBe(2);
    }

    // 4. Export SVG Bundle (ZIP).
    await page.getByRole("button", { name: /^Export$/i }).click();
    const zipPromise = page.waitForEvent("download");
    await page.getByRole("button", { name: /SVG Bundle \(ZIP\)/i }).click();
    const zipDownload = await zipPromise;
    expect(zipDownload.suggestedFilename()).toMatch(/\.zip$/);
    const zipPath = await zipDownload.path();
    expect(zipPath).toBeTruthy();
    if (zipPath) {
      const zipBuf = fs.readFileSync(zipPath);
      expect(zipBuf.length).toBeGreaterThan(100);
      expect(zipBuf[0]).toBe(0x50); // 'P'
      expect(zipBuf[1]).toBe(0x4b); // 'K'
    }

    // 5. Upload a .tf Terraform fixture -> verify IacImportPreviewModal -> Approve & Create Canvas.
    const tfContent = `
provider "aws" {
  region = "us-east-1"
}

resource "aws_vpc" "main" {
  cidr_block = "10.0.0.0/16"
}

resource "aws_s3_bucket" "assets" {
  bucket = "p2a-e2e-assets-bucket"
}

resource "aws_sqs_queue" "jobs" {
  name = "p2a-e2e-jobs-queue"
}
`.trim();

    await page.locator("input[type='file'][accept*='.tf']").setInputFiles({
      name: "web_stack.tf",
      mimeType: "text/plain",
      buffer: Buffer.from(tfContent, "utf8")
    });

    const iacModal = page.getByTestId("iac-import-preview-modal");
    await expect(iacModal).toBeVisible();
    await expect(iacModal).toContainText("Import Preview: web_stack.tf");
    await expect(iacModal).toContainText(/\d+ mapped resource\(s\)/);
    await expect(iacModal).toContainText(/\d+ unmapped/);

    await page.getByTestId("iac-import-approve-btn").click();
    await expect(iacModal).toHaveCount(0);
    await expect(page.getByTestId("status-banner")).toContainText('Imported IaC canvas');
    await expect(page.locator(".react-flow__node-awsService").first()).toBeVisible();
    expect(pageErrors).toEqual([]);
  });

  test("WLP-5: Stale Revision 409 -> ConflictResolutionModal Reload & Re-run Recovery", async ({
    page
  }) => {
    const pageErrors: string[] = [];
    page.on("pageerror", (err) => pageErrors.push(err.message));

    await enableE2eOfflineMockModel(page);
    await openSavedAwsExample(page);
    const docId = await extractDocIdFromHash(page);
    expect(docId).toBeTruthy();

    const main = page.locator("main[aria-label='Architecture Workspace']");
    const initialRev = Number(await main.getAttribute("data-document-revision"));

    // 1. Open AI Architect and generate an uncommitted patch proposal.
    await page.getByTestId("dock-panel").click();
    await page.getByTestId("dock-ai").click();
    const aiDrawer = page.getByTestId("ai-assistant-drawer");
    await expect(aiDrawer).toBeVisible();
    await aiDrawer.getByLabel("AI Prompt").fill("Add CloudFront CDN in front of ALB");
    await page.getByRole("button", { name: /Propose Semantic Patch/i }).click();
    const previewBanner = page.getByTestId("canvas-preview-banner");
    await expect(previewBanner).toBeVisible();

    // 2. Mutate the document revision behind the browser's back via real HTTP API with X-P2A-Token.
    const token = await page.evaluate(
      () => (window as unknown as { __P2A_BOOTSTRAP__?: { token?: string } }).__P2A_BOOTSTRAP__?.token ?? ""
    );
    expect(token.length).toBeGreaterThan(0);

    const bumpRes = await page.request.post(`/api/v1/documents/${encodeURIComponent(docId)}/commands/add-element`, {
      headers: {
        "Content-Type": "application/json",
        "X-P2A-Token": token
      },
      data: {
        expected_document_revision: initialRev,
        page_id: "page_main",
        element_type: "node",
        catalog_entry_id: "service:storage:amazon-simple-storage-service",
        slug: "amazon-simple-storage-service",
        label: "Concurrent S3 Bucket",
        request_id: "wlp5-concurrent-bump"
      }
    });
    expect(bumpRes.ok()).toBe(true);

    // 3. Click Approve & Commit on the stale AI proposal -> triggers real 409 APP_EDIT_GATE_CONFLICT.
    await previewBanner.getByRole("button", { name: /Approve & Commit/i }).click();

    const conflictModal = page.getByTestId("conflict-resolution-modal");
    await expect(conflictModal).toBeVisible();
    await expect(conflictModal).toContainText("Revision Conflict Detected");
    await expect(conflictModal).toContainText("APP_EDIT_GATE_CONFLICT");
    await expect(conflictModal.getByRole("button", { name: "Reload Latest Canvas" })).toBeVisible();
    await expect(conflictModal.getByRole("button", { name: "Reload & Re-run AI Prompt" })).toBeVisible();

    // 4. Click Reload Latest Canvas -> verifies recovery to the latest server revision.
    await conflictModal.getByRole("button", { name: "Reload Latest Canvas" }).click();
    await expect(conflictModal).toHaveCount(0);
    await expect(previewBanner).toHaveCount(0);

    const recoveredRev = Number(await main.getAttribute("data-document-revision"));
    expect(recoveredRev).toBe(initialRev + 1);
    expect(pageErrors).toEqual([]);
  });

  test("WLP-6 + WLP-7: Inline Rename, Cross-Page Copy/Paste, ? Shortcuts, Version Diff -> Preview, Findings Send to AI Patch", async ({
    page
  }) => {
    const pageErrors: string[] = [];
    page.on("pageerror", (err) => pageErrors.push(err.message));

    await openSavedAwsExample(page);

    const main = page.locator("main[aria-label='Architecture Workspace']");
    const firstServiceNode = page.locator(".react-flow__node-awsService").first();
    await expect(firstServiceNode).toBeVisible();
    const targetNodeId = await firstServiceNode.getAttribute("data-id");
    expect(targetNodeId).toBeTruthy();

    // 1. WLP-6C: Double-click an AWS service node label -> inline rename + Enter -> revision increments.
    // Pick a node with a wide label and click away from the centered bottom quick-connect '+' handle.
    const revBeforeRename = Number(await main.getAttribute("data-document-revision"));
    const nodeLabel = page.getByTestId(`node-label-${targetNodeId}`);
    const labelBox = await nodeLabel.boundingBox();
    expect(labelBox).not.toBeNull();
    await nodeLabel.dblclick({
      position: {
        x: Math.max(2, Math.floor((labelBox?.width ?? 20) - 4)),
        y: Math.max(2, Math.floor((labelBox?.height ?? 10) - 2))
      }
    });
    const renameInput = page.getByTestId(`node-rename-input-${targetNodeId}`);
    await expect(renameInput).toBeVisible();
    await renameInput.fill("Renamed Edge Service");
    await renameInput.press("Enter");

    await expect(page.getByTestId(`node-label-${targetNodeId}`)).toHaveText("Renamed Edge Service");
    await expect(page.getByTestId("status-banner")).toContainText(`Saved changes to "${targetNodeId}"`);
    const revAfterRename = Number(await main.getAttribute("data-document-revision"));
    expect(revAfterRename).toBe(revBeforeRename + 1);

    // 2. WLP-6D: Select node -> Ctrl+C -> create/switch to Page 2 -> Ctrl+V -> verify pasted on Page 2.
    await firstServiceNode.click({ force: true });
    await page.keyboard.press("Control+c");
    await expect(page.getByTestId("status-banner")).toContainText("Copied 1 element(s).");

    await page.getByTestId("page-add-btn").click();
    const tabsBar = page.getByTestId("page-tabs-bar");
    await expect(tabsBar.locator("[role='tab']")).toHaveCount(2);
    await expect(page.locator(".react-flow__node-awsService")).toHaveCount(0);

    await page.locator(".react-flow__pane").click({ position: { x: 40, y: 40 }, force: true });
    await page.keyboard.press("Control+v");
    await expect(page.getByTestId("status-banner")).toContainText(/Pasted 1 element\(s\) to page/i);
    await expect(page.locator(".react-flow__node-awsService")).toHaveCount(1);

    // 3. WLP-6E: Press '?' -> verify ShortcutsModal opens -> Escape closes it.
    await page.locator(".react-flow__pane").click({ position: { x: 40, y: 40 }, force: true });
    await page.keyboard.press("?");
    const shortcutsModal = page.getByTestId("shortcuts-modal");
    await expect(shortcutsModal).toBeVisible();
    await expect(shortcutsModal).toContainText("Keyboard Shortcuts");
    await page.keyboard.press("Escape");
    await expect(shortcutsModal).toHaveCount(0);

    // 4. WLP-7A: Open Version History -> Inspect Diff -> Preview on Canvas -> verify Approve Restore / Discard.
    await page.keyboard.press("Control+k");
    await page.getByTestId("quick-search-input").fill("Version History");
    await page.getByTestId("quick-search-item-action-version-history").click();
    const inspectBtn = page.locator("[data-testid^='version-inspect-diff-btn-']").last();
    await expect(inspectBtn).toBeVisible();
    await inspectBtn.click();

    const diffPanel = page.locator("[data-testid^='version-diff-panel-']").first();
    await expect(diffPanel).toBeVisible();
    await expect(diffPanel).toContainText(/Restore diff \(live r\d+ → r\d+\)/);

    const previewVersionBtn = diffPanel.locator("[data-testid^='version-preview-canvas-btn-']");
    await previewVersionBtn.click();
    const previewBanner = page.getByTestId("canvas-preview-banner");
    await expect(previewBanner).toBeVisible();
    await expect(previewBanner.getByRole("button", { name: "Approve Restore" })).toBeVisible();
    await expect(previewBanner.getByRole("button", { name: "Discard" })).toBeVisible();
    await previewBanner.getByRole("button", { name: "Discard" }).click();
    await expect(previewBanner).toHaveCount(0);

    // 5. WLP-7B: Switch to Findings tab -> Checklist -> Send to AI Patch -> opens AI drawer in patch mode with prefilled prompt (NO auto-submit).
    await page.getByTestId("workbench-tools-trigger").click();
    await page.getByRole("menuitem", { name: /^Findings/i }).click();
    await expect(page.getByText(/AWS Well-Architected & Security\/Cost Guardrails/i)).toBeVisible();
    const findingsScopeSelect = page.getByTestId("findings-page-select");
    await expect(findingsScopeSelect).toBeVisible();
    await findingsScopeSelect.selectOption("");
    await page.getByTestId("findings-tab-checklist").click();

    const sendToAiBtn = page.getByTestId("finding-send-ai-btn-0");
    await expect(sendToAiBtn).toBeVisible();
    await sendToAiBtn.click();

    const aiDrawer = page.getByTestId("ai-assistant-drawer");
    await expect(aiDrawer).toBeVisible();
    await expect(aiDrawer.getByRole("button", { name: /Propose Semantic Patch/i })).toBeVisible();
    const promptTextarea = aiDrawer.getByLabel("AI Prompt");
    const prefilledValue = await promptTextarea.inputValue();
    expect(prefilledValue).toContain("Fix Well-Architected finding");
    // Must NOT auto-submit.
    await expect(page.getByTestId("ai-proposal-card")).toHaveCount(0);
    await expect(page.getByTestId("canvas-preview-banner")).toHaveCount(0);
    expect(pageErrors).toEqual([]);
  });
});
