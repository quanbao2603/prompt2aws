import fs from "node:fs";
import http from "node:http";
import type { AddressInfo } from "node:net";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { expect, test } from "@playwright/test";

const here = path.dirname(fileURLToPath(import.meta.url));
const repoRoot = path.resolve(here, "..", "..", "..");
const wasmDemoDir = path.join(repoRoot, "frontend", "wasm-demo");
const wasmGluePath = path.join(wasmDemoDir, "pkg", "p2a_wasm.js");
const wasmBgPath = path.join(wasmDemoDir, "pkg", "p2a_wasm_bg.wasm");
const hasBuiltWasmPkg = fs.existsSync(wasmGluePath) && fs.existsSync(wasmBgPath);

const MIME_TYPES: Record<string, string> = {
  ".html": "text/html; charset=utf-8",
  ".js": "application/javascript; charset=utf-8",
  ".mjs": "application/javascript; charset=utf-8",
  ".css": "text/css; charset=utf-8",
  ".wasm": "application/wasm",
  ".json": "application/json; charset=utf-8",
  ".svg": "image/svg+xml; charset=utf-8"
};

const MULTI_PAGE_YAML = `schema_version: 1
spec_revision: "1.2"
meta:
  id: "e2e_multipage_wasm_demo"
  title: "E2E Multi-Page Demo"
  default_region: "us-east-1"
pages:
  - id: "page_ingest"
    name: "Ingest Flow"
    direction: "LR"
    profiles: ["aws"]
    topology:
      containers:
        - id: "aws_cloud"
          kind: "aws_cloud"
          label: "AWS Cloud"
      nodes:
        - id: "alpha_api"
          kind: "service"
          label: "Alpha Gateway"
          parent: "aws_cloud"
        - id: "alpha_queue"
          kind: "queue"
          label: "Alpha Queue"
          parent: "aws_cloud"
      edges:
        - id: "e_alpha"
          from: "alpha_api"
          to: "alpha_queue"
          label: "Enqueue Alpha"
          description: "Ingest API writes correlation_id messages to Alpha Queue."
  - id: "page_worker"
    name: "Worker Processing"
    direction: "TB"
    profiles: ["aws"]
    topology:
      containers:
        - id: "aws_cloud_w"
          kind: "aws_cloud"
          label: "AWS Cloud"
      nodes:
        - id: "beta_lambda"
          kind: "service"
          label: "Beta Processor"
          parent: "aws_cloud_w"
        - id: "beta_bucket"
          kind: "service"
          label: "Beta Archive"
          parent: "aws_cloud_w"
      edges:
        - id: "e_beta"
          from: "beta_lambda"
          to: "beta_bucket"
          label: "Archive Beta"
          description: "Worker writes encrypted snapshots to Beta Archive."
`;

function startStaticDemoServer(): Promise<{ server: http.Server; baseUrl: string }> {
  return new Promise((resolve, reject) => {
    const server = http.createServer((req, res) => {
      const reqPath = (req.url || "/").split("?")[0] || "/";
      const rel = reqPath === "/" ? "index.html" : reqPath.replace(/^\/+/, "");
      const resolved = path.resolve(wasmDemoDir, rel);
      const demoRoot = path.resolve(wasmDemoDir);
      if (resolved !== demoRoot && !resolved.startsWith(`${demoRoot}${path.sep}`)) {
        res.writeHead(403, { "Content-Type": "text/plain; charset=utf-8" });
        res.end("Forbidden");
        return;
      }
      if (!fs.existsSync(resolved) || fs.statSync(resolved).isDirectory()) {
        res.writeHead(404, { "Content-Type": "text/plain; charset=utf-8" });
        res.end("Not Found");
        return;
      }
      const ext = path.extname(resolved).toLowerCase();
      res.writeHead(200, {
        "Content-Type": MIME_TYPES[ext] || "application/octet-stream",
        "Cache-Control": "no-store"
      });
      fs.createReadStream(resolved).pipe(res);
    });
    server.on("error", reject);
    server.listen(0, "127.0.0.1", () => {
      const addr = server.address() as AddressInfo;
      resolve({ server, baseUrl: `http://127.0.0.1:${addr.port}` });
    });
  });
}

test.describe("EXT-D wasm-demo offline browser parity", () => {
  let server: http.Server;
  let baseUrl: string;

  test.beforeAll(async () => {
    const started = await startStaticDemoServer();
    server = started.server;
    baseUrl = started.baseUrl;
  });

  test.afterAll(async () => {
    await new Promise<void>((resolve) => {
      server.close(() => resolve());
    });
  });

  test("serves wasm-demo over local HTTP with strict CSP, zero storage, 11 tabs, and clean missing-pkg handling", async ({
    page
  }) => {
    const externalRequests: string[] = [];
    const pageErrors: string[] = [];

    page.on("request", (req) => {
      const url = req.url();
      if (!url.startsWith(baseUrl) && !url.startsWith("blob:") && !url.startsWith("data:")) {
        externalRequests.push(url);
      }
    });
    page.on("pageerror", (err) => pageErrors.push(err.message));

    const assetChecks = [
      ["/index.html", "text/html"],
      ["/demo.js", "application/javascript"],
      ["/samples.js", "application/javascript"],
      ["/renderers.js", "application/javascript"],
      ["/edge_inspector.js", "application/javascript"],
      ["/styles.css", "text/css"]
    ] as const;

    for (const [assetPath, expectedMime] of assetChecks) {
      const resp = await page.request.get(`${baseUrl}${assetPath}`);
      expect(resp.status()).toBe(200);
      expect(resp.headers()["content-type"]).toContain(expectedMime);
    }

    await page.goto(`${baseUrl}/index.html`);

    await expect(page.locator("#sample-select")).toBeVisible();
    await expect(
      page.locator('#sample-select option[value="serverless_incident_remediation"]')
    ).toHaveCount(1);
    await expect(page.locator("#page-select")).toBeVisible();
    await expect(page.locator(".tab-btn")).toHaveCount(11);
    await expect(page.locator('meta[http-equiv="Content-Security-Policy"]')).toHaveAttribute(
      "content",
      /default-src 'self' 'wasm-unsafe-eval'/
    );

    if (!hasBuiltWasmPkg) {
      await expect(page.locator("#issues-box")).toContainText("WASM bundle not built yet");
      await expect(page.locator("#issues-box")).toContainText("build-wasm-demo.ps1");
    }

    const storageAudit = await page.evaluate(() => ({
      localLen: window.localStorage.length,
      sessionLen: window.sessionStorage.length,
      cookie: document.cookie,
      foreignObjectCount: document.querySelectorAll("foreignObject").length
    }));
    expect(storageAudit.localLen).toBe(0);
    expect(storageAudit.sessionLen).toBe(0);
    expect(storageAudit.cookie).toBe("");
    expect(storageAudit.foreignObjectCount).toBe(0);
    expect(externalRequests).toEqual([]);
    expect(pageErrors).toEqual([]);
  });

  test("live WASM multi-page switching, serverless sample, YAML edits, cache invalidation, and keyboard/touch Edge Inspector", async ({
    page
  }) => {
    test.skip(!hasBuiltWasmPkg, "BLOCKED-ENVIRONMENT: wasm-pack missing; frontend/wasm-demo/pkg not built");

    const externalRequests: string[] = [];
    const pageErrors: string[] = [];
    const consoleErrors: string[] = [];

    page.on("request", (req) => {
      const url = req.url();
      if (!url.startsWith(baseUrl) && !url.startsWith("blob:") && !url.startsWith("data:")) {
        externalRequests.push(url);
      }
    });
    page.on("pageerror", (err) => pageErrors.push(err.message));
    page.on("console", (msg) => {
      if (msg.type() === "error") consoleErrors.push(msg.text());
    });

    await page.goto(`${baseUrl}/index.html`);
    await expect(page.locator("#issues-box")).toContainText("Validation PASS");

    // 1. Serverless Incident Remediation sample + keyboard/touch Edge Inspector
    await page.selectOption("#sample-select", "serverless_incident_remediation");
    await expect(page.locator("#yaml-input")).toHaveValue(/serverless_incident_remediation/);
    await expect(page.locator("#issues-box")).toContainText("Validation PASS");
    await expect(page.locator("#edge-inspector")).toBeVisible();

    const ssmEdgeBtn = page.locator('.edge-chip-btn[data-edge-id="e_orch_ssm"]');
    await ssmEdgeBtn.focus();
    await page.keyboard.press("Enter");
    await expect(page.locator("#edge-inspector-detail")).toContainText(
      "orchestrator_lambda -> ssm_parameter"
    );
    await expect(page.locator("#edge-inspector-detail")).toContainText("WithDecryption=true");

    const prEdgeBtn = page.locator('.edge-chip-btn[data-edge-id="e_rev_gh"]');
    await prEdgeBtn.click();
    await expect(page.locator("#edge-inspector-detail")).toContainText("human_reviewer -> github");
    await expect(page.locator("#edge-inspector-detail")).toContainText(
      "Mandatory human approval gate"
    );

    // Document-wide tab disclosure
    await page.click('.tab-btn[data-tab="terraform"]');
    await expect(page.locator(".scope-banner")).toContainText("Document-Wide Scope");

    // 2. Multi-page switching: page 0 -> page 1 -> page 0 across SVG, Layout, Draw.io, Mermaid
    await page.click('.tab-btn[data-tab="svg"]');
    await page.fill("#yaml-input", MULTI_PAGE_YAML);
    await page.click("#btn-run");

    const pageOptions = page.locator("#page-select option");
    await expect(pageOptions).toHaveCount(2);
    await expect(page.locator("#page-select")).toHaveValue("page_ingest");

    const svgSrc0 = await page.locator("img.svg-preview-img").getAttribute("src");
    expect(svgSrc0).toMatch(/^blob:/);
    await expect(page.locator("#edge-inspector-detail")).toContainText("Ingest API writes");

    await page.click('.tab-btn[data-tab="layout"]');
    await expect(page.locator("#viewport")).toContainText("alpha_api");
    await expect(page.locator("#viewport")).not.toContainText("beta_lambda");

    await page.click('.tab-btn[data-tab="drawio"]');
    await expect(page.locator("#viewport")).toContainText("Alpha Gateway");
    await expect(page.locator("#viewport")).not.toContainText("Beta Processor");

    await page.click('.tab-btn[data-tab="mermaid"]');
    await expect(page.locator("#viewport")).toContainText("Alpha Gateway");
    await expect(page.locator("#viewport")).toContainText("EXPORT_FIDELITY_EDGE_DESCRIPTION_OMITTED");

    // Switch to page 1
    await page.selectOption("#page-select", "page_worker");
    await expect(page.locator("#viewport")).toContainText("Beta Processor");
    await expect(page.locator("#viewport")).not.toContainText("Alpha Gateway");

    await page.click('.tab-btn[data-tab="svg"]');
    const svgSrc1 = await page.locator("img.svg-preview-img").getAttribute("src");
    expect(svgSrc1).toMatch(/^blob:/);
    expect(svgSrc1).not.toBe(svgSrc0);
    await expect(page.locator("#edge-inspector-detail")).toContainText("Beta Archive");

    // Switch back to page 0 -> cache hit
    await page.selectOption("#page-select", "page_ingest");
    await expect(page.locator("#status-left")).toContainText("cached");
    await expect(page.locator("#edge-inspector-detail")).toContainText("Alpha Queue");

    // 3. Edit YAML to remove page_worker -> page selector resets cleanly and cache invalidates
    const singlePageOnly = MULTI_PAGE_YAML.split('  - id: "page_worker"')[0] || MULTI_PAGE_YAML;
    await page.fill("#yaml-input", singlePageOnly);
    await expect(page.locator("#page-select option")).toHaveCount(1);
    await expect(page.locator("#page-select")).toHaveValue("page_ingest");
    await page.click("#btn-run");
    await expect(page.locator("#status-left")).toContainText("ms");

    // Invalid YAML handling
    await page.fill("#yaml-input", "not: [valid: yaml");
    await expect(page.locator("#page-select")).toBeDisabled();
    await expect(page.locator("#issues-box")).toContainText("WASM_PARSE_ERROR");

    const storageAudit = await page.evaluate(() => ({
      localLen: window.localStorage.length,
      sessionLen: window.sessionStorage.length,
      foreignObjectCount: document.querySelectorAll("foreignObject").length
    }));
    expect(storageAudit.localLen).toBe(0);
    expect(storageAudit.sessionLen).toBe(0);
    expect(storageAudit.foreignObjectCount).toBe(0);
    expect(externalRequests).toEqual([]);
    expect(pageErrors).toEqual([]);
    expect(consoleErrors).toEqual([]);
  });
});
