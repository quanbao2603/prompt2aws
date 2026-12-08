import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { expect, test, type Page } from "@playwright/test";

const here = path.dirname(fileURLToPath(import.meta.url));
const repoRoot = path.resolve(here, "..", "..", "..");
const serverlessFixturePath = path.join(
  repoRoot,
  "fixtures",
  "schema",
  "serverless_incident_remediation.p2a.yaml"
);

const EXAMPLE_PREFIXES = [
  "golden_aws_workload_discovery",
  "golden_logical_architecture",
  "golden_logical_order_platform",
  "golden_shorthand",
  "shorthand_serverless_api",
  "sample_ha_three_tier",
  "sample_event_driven_eda"
];

const REGIONAL_NODES = [
  "demo_lambda",
  "log_group_demo",
  "cloudwatch_alarm",
  "eventbridge_rule",
  "orchestrator_lambda",
  "log_group_orchestrator",
  "ssm_parameter",
  "bedrock_converse"
] as const;

const EXTERNAL_NODES = ["developer", "human_reviewer", "github"] as const;

const ALL_EDGE_IDS = [
  "e_dev_demo",
  "e_demo_logs",
  "e_logs_alarm",
  "e_alarm_eb",
  "e_eb_orch",
  "e_orch_logs",
  "e_orch_ssm",
  "e_orch_gh_read",
  "e_orch_bedrock",
  "e_orch_gh_pr",
  "e_rev_gh"
] as const;

interface IntRect {
  x: number;
  y: number;
  w: number;
  h: number;
}

interface RustNodeGeometry {
  body_rect: IntRect;
  label_rect: IntRect;
  label_lines: string[];
}

interface RustEdgeRoute {
  id: string;
  from: string;
  to: string;
  label_rect?: IntRect | null;
  label_lines?: string[];
  label_truncated?: boolean;
}

interface RustLayoutDto {
  page_id: string;
  containers: Record<string, { outer_rect: IntRect; header_rect: IntRect }>;
  nodes: Record<string, RustNodeGeometry>;
  edges: Record<string, RustEdgeRoute>;
  quality: {
    hard: {
      node_overlaps: number;
      containment_violations: number;
      sibling_container_overlaps: number;
      edge_node_intersections: number;
      non_orthogonal_segments: number;
      collinear_edge_overlaps: number;
      non_finite_or_overflow: number;
    };
    missing_visible_edge_labels: number;
    edge_label_body_overlaps: number;
    edge_label_header_overlaps: number;
    edge_label_label_overlaps: number;
    label_search_budget_exhausted: boolean;
  };
}

function unionRect(a: IntRect, b: IntRect): IntRect {
  if (b.w <= 0 || b.h <= 0) return a;
  const minX = Math.min(a.x, b.x);
  const minY = Math.min(a.y, b.y);
  const maxR = Math.max(a.x + a.w, b.x + b.w);
  const maxB = Math.max(a.y + a.h, b.y + b.h);
  return { x: minX, y: minY, w: maxR - minX, h: maxB - minY };
}

function rectContains(outer: IntRect, inner: IntRect, tol = 0): boolean {
  return (
    inner.x >= outer.x - tol &&
    inner.y >= outer.y - tol &&
    inner.x + inner.w <= outer.x + outer.w + tol &&
    inner.y + inner.h <= outer.y + outer.h + tol
  );
}

function rectsOverlap(a: IntRect, b: IntRect, margin = 0): boolean {
  return (
    a.x < b.x + b.w - margin &&
    a.x + a.w > b.x + margin &&
    a.y < b.y + b.h - margin &&
    a.y + a.h > b.y + margin
  );
}

async function fetchRustLayout(page: Page, docId: string): Promise<RustLayoutDto> {
  return page.evaluate(async (id) => {
    const token = window.__P2A_BOOTSTRAP__?.token ?? "";
    const res = await fetch(`/api/v1/documents/${encodeURIComponent(id)}/layout`, {
      headers: { "X-P2A-Token": token }
    });
    if (!res.ok) throw new Error(`GET layout failed: ${res.status}`);
    const body = (await res.json()) as { layouts: RustLayoutDto[] };
    return body.layouts[0];
  }, docId);
}

async function exportSvg(page: Page, docId: string, theme: "aws_official" | "dark"): Promise<string> {
  return page.evaluate(
    async ({ id, exportTheme }) => {
      const token = window.__P2A_BOOTSTRAP__?.token ?? "";
      const res = await fetch(`/api/v1/documents/${encodeURIComponent(id)}/export`, {
        method: "POST",
        headers: { "Content-Type": "application/json", "X-P2A-Token": token },
        body: JSON.stringify({ format: "svg", page_id: "page_main", theme: exportTheme })
      });
      if (!res.ok) throw new Error(`POST export (${exportTheme}) failed: ${res.status}`);
      const payload = (await res.json()) as { content: { data: string } };
      return payload.content.data;
    },
    { id: docId, exportTheme: theme }
  );
}

test.describe("DQA-5 Serverless Incident Remediation E2E Regression", () => {
  test("imports synthetic fixture, verifies containment/edges/Inspector constraints, reload persistence, and SVG escaping", async ({
    page
  }) => {
    expect(fs.existsSync(serverlessFixturePath)).toBe(true);

    const pageErrors: string[] = [];
    const consoleErrors: string[] = [];
    const failedRequests: string[] = [];
    const dialogs: string[] = [];

    page.on("pageerror", (err) => pageErrors.push(err.message));
    page.on("console", (msg) => {
      if (msg.type() === "error") consoleErrors.push(msg.text());
    });
    page.on("dialog", async (dialog) => {
      dialogs.push(dialog.message());
      await dialog.dismiss();
    });
    page.on("requestfailed", (req) => {
      const errorText = req.failure()?.errorText ?? "failed";
      if (req.url().includes("/api/v1/events") && errorText === "net::ERR_ABORTED") {
        return;
      }
      failedRequests.push(`${req.method()} ${req.url()}: ${errorText}`);
    });
    page.on("response", (res) => {
      if (res.status() >= 400) failedRequests.push(`${res.status()} ${res.url()}`);
    });

    // 1. Wait cleanly for initial workspace bootstrap (matching dqa4_canvas_geometry.spec.ts).
    const initDocsPromise = page.waitForResponse(
      (res) => res.url().endsWith("/api/v1/documents") && res.request().method() === "GET"
    );
    const initMetaPromise = page.waitForResponse(
      (res) => res.url().endsWith("/api/v1/catalog/metadata") && res.request().method() === "GET"
    );
    await page.goto("/");
    await expect(page.locator("header")).toBeVisible();
    const [initDocsRes] = await Promise.all([initDocsPromise, initMetaPromise]);
    const initDocsBody = (await initDocsRes.json()) as { documents?: Array<{ id: string }> };
    const hasInitialUserDoc = (initDocsBody.documents ?? []).some(
      (d) => !EXAMPLE_PREFIXES.some((p) => d.id.startsWith(p))
    );
    if (hasInitialUserDoc) {
      await expect(page.getByTestId("architecture-canvas")).toBeVisible();
    } else {
      await expect(page.getByTestId("welcome-empty-state")).toBeVisible();
    }

    // 2. Import fixtures/schema/serverless_incident_remediation.p2a.yaml via the file input.
    const importResponsePromise = page.waitForResponse(
      (res) => res.url().endsWith("/api/v1/documents/import-yaml") && res.request().method() === "POST"
    );
    await page.locator("input[type='file'][accept*='.yaml']").setInputFiles(serverlessFixturePath);
    const importRes = await importResponsePromise;
    expect(importRes.ok()).toBe(true);
    const importBody = (await importRes.json()) as {
      document: { meta: { id: string } };
      summary?: { id: string } | null;
    };
    const docId = importBody.summary?.id ?? importBody.document.meta.id;
    expect(docId).toBeTruthy();

    await expect(page.getByTestId("status-banner")).toContainText("validated with Rust schema");
    await expect(page.getByTestId("architecture-canvas")).toBeVisible();
    await expect(page.locator("[data-route-source='rust']").first()).toBeVisible();
    await expect(page.locator("[data-edge-label='e_orch_gh_pr']")).toBeVisible();

    // 3. Verify Rust layout API geometry, containment, and 0 overlap/containment violations.
    const rustLayout = await fetchRustLayout(page, docId);
    expect(rustLayout.page_id).toBe("page_main");
    expect(rustLayout.quality.hard).toEqual({
      node_overlaps: 0,
      containment_violations: 0,
      sibling_container_overlaps: 0,
      edge_node_intersections: 0,
      non_orthogonal_segments: 0,
      collinear_edge_overlaps: 0,
      non_finite_or_overflow: 0
    });
    expect(rustLayout.quality.missing_visible_edge_labels).toBe(0);
    expect(rustLayout.quality.edge_label_body_overlaps).toBe(0);
    expect(rustLayout.quality.edge_label_header_overlaps).toBe(0);
    expect(rustLayout.quality.edge_label_label_overlaps).toBe(0);
    expect(rustLayout.quality.label_search_budget_exhausted).toBe(false);

    const awsCloudRect = rustLayout.containers.aws_cloud?.outer_rect;
    const regionRect = rustLayout.containers.region_us_east_1?.outer_rect;
    expect(awsCloudRect).toBeTruthy();
    expect(regionRect).toBeTruthy();
    expect(rectContains(awsCloudRect, regionRect)).toBe(true);

    for (const nid of REGIONAL_NODES) {
      const ng = rustLayout.nodes[nid];
      expect(ng, `Missing regional node ${nid} in Rust layout`).toBeTruthy();
      const bounds = unionRect(ng.body_rect, ng.label_rect);
      expect(
        rectContains(regionRect, bounds),
        `Regional node ${nid} (${JSON.stringify(bounds)}) must stay inside region_us_east_1 (${JSON.stringify(regionRect)})`
      ).toBe(true);
    }

    for (const nid of EXTERNAL_NODES) {
      const ng = rustLayout.nodes[nid];
      expect(ng, `Missing external node ${nid} in Rust layout`).toBeTruthy();
      const bounds = unionRect(ng.body_rect, ng.label_rect);
      expect(
        rectsOverlap(regionRect, bounds),
        `External node ${nid} must sit outside region_us_east_1`
      ).toBe(false);
      expect(
        rectsOverlap(awsCloudRect, bounds),
        `External node ${nid} must sit outside aws_cloud`
      ).toBe(false);
    }

    // Verify both distinct Log Groups and both Orchestrator -> GitHub edges in Rust layout.
    const logDemoBounds = unionRect(
      rustLayout.nodes.log_group_demo.body_rect,
      rustLayout.nodes.log_group_demo.label_rect
    );
    const logOrchBounds = unionRect(
      rustLayout.nodes.log_group_orchestrator.body_rect,
      rustLayout.nodes.log_group_orchestrator.label_rect
    );
    expect(rectsOverlap(logDemoBounds, logOrchBounds)).toBe(false);

    for (const eid of ALL_EDGE_IDS) {
      const route = rustLayout.edges[eid];
      expect(route, `Missing edge ${eid} in Rust layout`).toBeTruthy();
      expect(route.label_lines?.length ?? 0, `Empty Rust label_lines for ${eid}`).toBeGreaterThan(0);
      expect(route.label_rect, `Missing Rust label_rect for ${eid}`).toBeTruthy();
      expect(route.label_rect!.w).toBeGreaterThan(0);
      expect(route.label_rect!.h).toBeGreaterThan(0);
    }
    expect(
      rectsOverlap(rustLayout.edges.e_orch_gh_read.label_rect!, rustLayout.edges.e_orch_gh_pr.label_rect!)
    ).toBe(false);

    // Verify DOM containment, both distinct Log Groups, and all edge chips visible inside viewport.
    await expect(page.getByTestId("node-label-log_group_demo")).toContainText("Log Group Demo");
    await expect(page.getByTestId("node-label-log_group_orchestrator")).toContainText(
      "Log Group Orchestrator"
    );
    await expect(page.locator("[data-edge-label='e_orch_gh_read']")).toContainText("Read Repo");
    await expect(page.locator("[data-edge-label='e_orch_gh_pr']")).toContainText("Open PR");

    const domCheck = await page.evaluate(
      ({ regionalIds, externalIds, edgeIds, layout }) => {
        const canvas = document.querySelector("[data-testid='architecture-canvas']") as HTMLElement | null;
        const vp = document.querySelector(".react-flow__viewport") as HTMLElement | null;
        if (!canvas || !vp) throw new Error("Missing canvas or viewport");
        const canvasBox = canvas.getBoundingClientRect();
        const vpRect = vp.getBoundingClientRect();
        const scaleMatch = vp.style.transform.match(/scale\(([-0-9.]+)\)/);
        const zoom = scaleMatch ? Number(scaleMatch[1]) : 1;

        const toLogical = (r: DOMRect): IntRect => ({
          x: (r.left - vpRect.left) / zoom,
          y: (r.top - vpRect.top) / zoom,
          w: r.width / zoom,
          h: r.height / zoom
        });
        const contains = (outer: IntRect, inner: IntRect, tol = 3) =>
          inner.x >= outer.x - tol &&
          inner.y >= outer.y - tol &&
          inner.x + inner.w <= outer.x + outer.w + tol &&
          inner.y + inner.h <= outer.y + outer.h + tol;
        const overlaps = (a: IntRect, b: IntRect, margin = 1) =>
          a.x < b.x + b.w - margin &&
          a.x + a.w > b.x + margin &&
          a.y < b.y + b.h - margin &&
          a.y + a.h > b.y + margin;

        const issues: string[] = [];
        const regionEl = document.querySelector(".react-flow__node[data-id='region_us_east_1']");
        if (!regionEl) {
          return { issues: ["Missing region_us_east_1 DOM node"] };
        }
        const regionDom = toLogical(regionEl.getBoundingClientRect());

        for (const nid of regionalIds) {
          const nodeEl = document.querySelector(`.react-flow__node[data-id='${nid}']`);
          const labelEl = document.querySelector(`[data-testid='node-label-${nid}']`);
          if (!nodeEl || !labelEl) {
            issues.push(`Missing DOM element for regional node ${nid}`);
            continue;
          }
          const nodeDom = toLogical(nodeEl.getBoundingClientRect());
          const labelDom = toLogical(labelEl.getBoundingClientRect());
          if (!contains(regionDom, nodeDom) || !contains(regionDom, labelDom)) {
            issues.push(`Regional node ${nid} escapes region_us_east_1 in DOM`);
          }
        }

        for (const nid of externalIds) {
          const nodeEl = document.querySelector(`.react-flow__node[data-id='${nid}']`);
          const labelEl = document.querySelector(`[data-testid='node-label-${nid}']`);
          if (!nodeEl || !labelEl) {
            issues.push(`Missing DOM element for external node ${nid}`);
            continue;
          }
          const nodeDom = toLogical(nodeEl.getBoundingClientRect());
          const labelDom = toLogical(labelEl.getBoundingClientRect());
          if (overlaps(regionDom, nodeDom) || overlaps(regionDom, labelDom)) {
            issues.push(`External node ${nid} overlaps region_us_east_1 in DOM`);
          }
        }

        for (const eid of edgeIds) {
          const chip = document.querySelector(`[data-edge-label='${eid}']`) as HTMLElement | null;
          if (!chip) {
            issues.push(`Missing DOM edge chip for ${eid}`);
            continue;
          }
          const r = chip.getBoundingClientRect();
          if (r.width <= 0 || r.height <= 0) {
            issues.push(`Edge chip ${eid} has empty bounding box`);
          }
          if (
            r.left < canvasBox.left - 1 ||
            r.top < canvasBox.top - 1 ||
            r.right > canvasBox.right + 1 ||
            r.bottom > canvasBox.bottom + 1
          ) {
            issues.push(
              `Edge chip ${eid} (${r.left},${r.top},${r.right},${r.bottom}) is outside canvas viewport (${canvasBox.left},${canvasBox.top},${canvasBox.right},${canvasBox.bottom})`
            );
          }
          const expectedLines = layout.edges[eid]?.label_lines ?? [];
          for (const line of expectedLines) {
            if (!chip.textContent?.includes(line)) {
              issues.push(`Edge chip ${eid} missing Rust label_line "${line}"`);
            }
          }
        }

        const readChip = document.querySelector("[data-edge-label='e_orch_gh_read']");
        const prChip = document.querySelector("[data-edge-label='e_orch_gh_pr']");
        if (readChip && prChip) {
          const r1 = toLogical(readChip.getBoundingClientRect());
          const r2 = toLogical(prChip.getBoundingClientRect());
          if (overlaps(r1, r2)) {
            issues.push("e_orch_gh_read and e_orch_gh_pr chips overlap in DOM");
          }
        }

        return { issues };
      },
      {
        regionalIds: [...REGIONAL_NODES],
        externalIds: [...EXTERNAL_NODES],
        edgeIds: [...ALL_EDGE_IDS],
        layout: rustLayout
      }
    );
    expect(domCheck.issues, "Canvas DOM containment & viewport parity issues").toEqual([]);

    // 4. Select edges and verify Inspector shows full Edge.description constraints without truncation or HTML injection.
    const inspector = page.getByLabel("Properties Inspector Drawer");
    const openEdgeInInspector = async (edgeId: string) => {
      if (await inspector.isVisible()) {
        await inspector.getByRole("button", { name: /Close inspector/i }).click();
        await expect(inspector).toBeHidden();
      }
      const chip = page.locator(`[data-edge-label='${edgeId}']`);
      await expect(chip).toBeVisible();
      await chip.click();
      await expect(inspector).toBeVisible();
      await expect(inspector.getByTestId("edge-description-input")).toBeVisible();
    };

    const expectedEdgeDescriptions: Array<{
      id: string;
      endpoints: string;
      label: string;
      description: string;
      mustInclude: string[];
    }> = [
      {
        id: "e_dev_demo",
        endpoints: "developer → demo_lambda",
        label: "Invoke Demo",
        description:
          "Developer invokes Demo Lambda to reproduce startup failure caused by missing REQUIRED_BUCKET env var (typo REQUIRED_BUKET).",
        mustInclude: ["REQUIRED_BUCKET", "REQUIRED_BUKET"]
      },
      {
        id: "e_logs_alarm",
        endpoints: "log_group_demo → cloudwatch_alarm",
        label: "Metric Filter ALARM",
        description:
          "CloudWatch metric filter evaluates error events in Log Group Demo and transitions CloudWatch Alarm using an explicit ALARM state filter.",
        mustInclude: ["ALARM state filter"]
      },
      {
        id: "e_orch_ssm",
        endpoints: "orchestrator_lambda → ssm_parameter",
        label: "GetParameter (Decrypt)",
        description:
          "Orchestrator Lambda calls ssm:GetParameter with WithDecryption=true to read SecureString configuration without logging plaintext secrets.",
        mustInclude: ["WithDecryption=true", "SecureString"]
      },
      {
        id: "e_orch_gh_read",
        endpoints: "orchestrator_lambda → github",
        label: "Read Repo",
        description:
          "Orchestrator Lambda fetches repository context restricted to the 3-file path allowlist (src/handler.py, src/config.py, tests/test_handler.py).",
        mustInclude: ["3-file path allowlist"]
      },
      {
        id: "e_orch_bedrock",
        endpoints: "orchestrator_lambda → bedrock_converse",
        label: "Converse API",
        description:
          "Orchestrator Lambda calls Bedrock Converse API under prompt-injection boundary (untrusted log lines isolated as data) and applies strict JSON/patch validation.",
        mustInclude: ["prompt-injection boundary", "JSON/patch validation"]
      },
      {
        id: "e_rev_gh",
        endpoints: "human_reviewer → github",
        label: "Review & Approve PR",
        description:
          "Mandatory human approval gate: Human Reviewer inspects the validated patch and correlation_id before approving or rejecting the PR.",
        mustInclude: ["Mandatory human approval gate"]
      },
      {
        id: "e_orch_gh_pr",
        endpoints: "orchestrator_lambda → github",
        label: "Open PR",
        description:
          "Orchestrator Lambda opens a pull request on GitHub with the validated 3-file-allowlisted patch and correlation_id; never auto-merges.",
        mustInclude: ["3-file-allowlisted patch", "never auto-merges"]
      }
    ];

    for (const item of expectedEdgeDescriptions) {
      await openEdgeInInspector(item.id);
      await expect(inspector.getByTestId("edge-endpoints")).toHaveText(item.endpoints);
      await expect(inspector.getByTestId("edge-label-input")).toHaveValue(item.label);
      const descInput = inspector.getByTestId("edge-description-input");
      await expect(descInput).toHaveValue(item.description);
      const actualVal = await descInput.inputValue();
      for (const token of item.mustInclude) {
        expect(actualVal).toContain(token);
      }
    }

    // 5. Edit e_orch_gh_pr description (including HTML-like characters to verify zero HTML injection),
    //    verify reload persistence, and verify SVG export escaping & zero <foreignObject>.
    const main = page.locator("main[aria-label='Architecture Workspace']");
    const revBeforeEdit = Number(await main.getAttribute("data-document-revision"));
    const updatedPrDescription =
      'Updated PR gate: <script>window.__p2aXss=1</script> & <img src=x onerror="window.__p2aXss=2"> 3-file allowlist (<3 files); never auto-merges.';

    const prDescInput = inspector.getByTestId("edge-description-input");
    await prDescInput.fill(updatedPrDescription);
    await inspector.getByRole("button", { name: /^Save$/ }).click();
    await expect(page.getByTestId("status-banner")).toContainText('Updated edge "e_orch_gh_pr"');
    expect(Number(await main.getAttribute("data-document-revision"))).toBe(revBeforeEdit + 1);

    // Ensure no HTML/script injection occurred inside the Inspector or window.
    expect(await inspector.locator("script, img[src='x']").count()).toBe(0);
    expect(await page.evaluate(() => (window as unknown as { __p2aXss?: unknown }).__p2aXss)).toBeUndefined();

    // Reload and verify edited Edge.description survives cleanly.
    await page.reload();
    await expect(page.getByTestId("architecture-canvas")).toBeVisible();
    await openEdgeInInspector("e_orch_gh_pr");
    await expect(inspector.getByTestId("edge-description-input")).toHaveValue(updatedPrDescription);

    // Export SVG across aws_official & dark themes and verify <title>/<desc> XML escaping + zero <foreignObject>.
    for (const exportTheme of ["aws_official", "dark"] as const) {
      const svgText = await exportSvg(page, docId, exportTheme);
      expect(svgText).toContain("<svg");
      expect(svgText).not.toMatch(/<foreignobject/i);
      expect(svgText).not.toMatch(/<script/i);
      expect(svgText).toContain("<title>Open PR</title>");
      expect(svgText).toContain(
        "<desc>Updated PR gate: &lt;script&gt;window.__p2aXss=1&lt;/script&gt; &amp; &lt;img src=x onerror=&quot;window.__p2aXss=2&quot;&gt; 3-file allowlist (&lt;3 files); never auto-merges.</desc>"
      );
      expect(svgText).toContain("<title>Invoke Demo</title>");
      expect(svgText).toContain("REQUIRED_BUCKET");
      expect(svgText).toContain("REQUIRED_BUKET");
      expect(svgText).toContain("<title>GetParameter (Decrypt)</title>");
      expect(svgText).toContain("WithDecryption=true");
      expect(svgText).toContain("<title>Read Repo</title>");
      expect(svgText).toContain("3-file path allowlist");
      expect(svgText).toContain("<title>Review &amp; Approve PR</title>");
      expect(svgText).toContain("Mandatory human approval gate");
    }

    expect(dialogs).toEqual([]);
    expect(pageErrors).toEqual([]);
    expect(consoleErrors).toEqual([]);
    expect(failedRequests).toEqual([]);
  });
});
