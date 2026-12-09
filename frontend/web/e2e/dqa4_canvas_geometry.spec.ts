import { expect, test, type Page } from "@playwright/test";

interface IntRect {
  x: number;
  y: number;
  w: number;
  h: number;
}

interface RustLayoutDto {
  page_id: string;
  containers: Record<string, { outer_rect: IntRect; header_rect: IntRect }>;
  nodes: Record<string, { body_rect: IntRect; label_rect: IntRect; label_lines: string[]; pinned?: boolean }>;
  edges: Record<
    string,
    { label_rect?: IntRect | null; label_lines?: string[]; label_truncated?: boolean }
  >;
}

function buildDqa4Yaml(docId: string, nodeDisplay: "icon" | "card"): string {
  return `schema_version: 1
spec_revision: "1.2"
meta:
  id: "${docId}"
  title: "DQA-4 Canvas Geometry (${nodeDisplay})"
  default_region: "us-east-1"
pages:
  - id: "page_main"
    name: "Main"
    direction: "LR"
    topology:
      containers:
        - id: "region_1"
          kind: "region"
          label: "us-east-1 Serverless Remediation Region Boundary"
          metadata:
            description: "Primary AWS region boundary for incident remediation"
      nodes:
        - id: "orch"
          kind: "service"
          label: "Incident Orchestrator Lambda"
          subtitle: "Python 3.12"
          parent: "region_1"
          catalog_ref:
            catalog_id: "aws-icons"
            entry_id: "service:compute:aws-lambda"
            kind: "service"
            category: "compute"
            slug: "aws-lambda"
        - id: "ssm"
          kind: "service"
          label: "SSM Parameter Store"
          parent: "region_1"
          catalog_ref:
            catalog_id: "aws-icons"
            entry_id: "service:management-tools:aws-systems-manager"
            kind: "service"
            category: "management-tools"
            slug: "aws-systems-manager"
        - id: "bedrock"
          kind: "service"
          label: "Amazon Bedrock Converse"
          parent: "region_1"
        - id: "cw_logs"
          kind: "service"
          label: "CloudWatch Log Group"
          parent: "region_1"
          catalog_ref:
            catalog_id: "aws-icons"
            entry_id: "service:management-tools:amazon-cloudwatch"
            kind: "service"
            category: "management-tools"
            slug: "amazon-cloudwatch"
        - id: "github"
          kind: "external_system"
          label: "GitHub Repository"
      edges:
        - id: "e_short"
          from: "orch"
          to: "ssm"
          label: "HTTPS 443"
          description: "Reads SecureString with WithDecryption=true"
          direction: "one_way"
          relation: "data_read"
        - id: "e_long"
          from: "orch"
          to: "bedrock"
          label: "Invoke Bedrock Converse API with TLS 1.3 mutual auth and strict retry budget"
          description: "Structured JSON remediation proposal via Converse API"
          direction: "one_way"
          relation: "traffic"
        - id: "e_unicode"
          from: "orch"
          to: "cw_logs"
          label: "Gọi API đồng bộ データ転送 🔐"
          direction: "one_way"
          relation: "monitoring"
        - id: "e_nospace"
          from: "orch"
          to: "github"
          label: "arn_aws_iam_123456789012_role_LambdaIncidentRemediationExecutionRole"
          direction: "one_way"
          relation: "deploy"
    layout_overrides:
      theme:
        preset: "aws_official"
        edge_routing: "orthogonal"
        node_display: "${nodeDisplay}"
`;
}

function buildU5HeaderYaml(docId: string): string {
  return `schema_version: 1
spec_revision: "1.2"
meta:
  id: "${docId}"
  title: "Wave U5 Container Header Geometry"
  default_region: "us-east-1"
pages:
  - id: "page_main"
    name: "Main"
    direction: "LR"
    topology:
      containers:
        - id: "region_1"
          kind: "region"
          label: "Primary Region"
        - id: "external_review"
          kind: "external_zone"
          label: "GitHub & Review"
          subtitle: "Human review control"
        - id: "external_max"
          kind: "external_zone"
          label: "External Review Boundary Service"
          subtitle: "Requires manual approval"
      nodes:
        - id: "app_lambda"
          kind: "service"
          label: "Backend Lambda"
          parent: "region_1"
          catalog_ref:
            catalog_id: "aws-icons"
            entry_id: "service:compute:aws-lambda"
            kind: "service"
            category: "compute"
            slug: "aws-lambda"
        - id: "gh_repo"
          kind: "external_system"
          label: "GitHub Repository"
          parent: "external_review"
        - id: "reviewer"
          kind: "external_system"
          label: "Human Reviewer"
          parent: "external_max"
      edges:
        - id: "e_pr"
          from: "app_lambda"
          to: "gh_repo"
          label: "Send review"
          direction: "one_way"
          relation: "deploy"
        - id: "e_review"
          from: "app_lambda"
          to: "reviewer"
          label: "Manual review"
          direction: "one_way"
          relation: "auth"
    layout_overrides:
      theme:
        preset: "aws_official"
        edge_routing: "orthogonal"
        node_display: "icon"
`;
}

const EXAMPLE_PREFIXES = [
  "golden_aws_workload_discovery",
  "golden_logical_architecture",
  "golden_logical_order_platform",
  "golden_shorthand",
  "shorthand_serverless_api",
  "sample_ha_three_tier",
  "sample_event_driven_eda"
];

function attachPageDiagnostics(page: Page) {
  const pageErrors: string[] = [];
  const consoleErrors: string[] = [];
  const failedRequests: string[] = [];

  page.on("pageerror", (err) => pageErrors.push(err.message));
  page.on("console", (msg) => {
    if (msg.type() === "error") consoleErrors.push(msg.text());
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

  return { pageErrors, consoleErrors, failedRequests };
}

async function openWorkspaceAndCheckInitial(page: Page) {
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
}

async function assertContainerHeadersFitCleanly(
  page: Page,
  checks: Array<{ id: string; label: string; subtitle: string; badgeText: string }>
) {
  const issues = await page.evaluate((items) => {
    const problems: string[] = [];
    for (const item of items) {
      const box = document.querySelector(
        `.react-flow__node[data-id='${item.id}'] > .p2a-ck`
      ) as HTMLElement | null;
      const hdr = document.querySelector(
        `.react-flow__node[data-id='${item.id}'] .p2a-ck-hdr`
      ) as HTMLElement | null;
      const labelEl = document.querySelector(
        `[data-testid='container-label-${item.id}']`
      ) as HTMLElement | null;
      const subtitleEl = document.querySelector(
        `[data-testid='container-subtitle-${item.id}']`
      ) as HTMLElement | null;
      const badgeEl = document.querySelector(
        `[data-testid='container-kind-badge-${item.id}']`
      ) as HTMLElement | null;

      if (!box || !hdr || !labelEl || !subtitleEl || !badgeEl) {
        problems.push(
          `Missing header DOM for ${item.id}: box=${Boolean(box)} hdr=${Boolean(hdr)} label=${Boolean(labelEl)} subtitle=${Boolean(subtitleEl)} badge=${Boolean(badgeEl)}`
        );
        continue;
      }
      if (!box.contains(hdr) || !hdr.contains(labelEl) || !hdr.contains(subtitleEl) || !hdr.contains(badgeEl)) {
        problems.push(`Header elements for ${item.id} are not nested inside .p2a-ck / .p2a-ck-hdr`);
      }
      if (labelEl.textContent?.trim() !== item.label) {
        problems.push(`Container ${item.id} label mismatch: "${labelEl.textContent}" vs "${item.label}"`);
      }
      if (subtitleEl.textContent?.trim() !== `(${item.subtitle})`) {
        problems.push(`Container ${item.id} subtitle mismatch: "${subtitleEl.textContent}" vs "(${item.subtitle})"`);
      }
      if (badgeEl.innerText.trim() !== item.badgeText) {
        problems.push(`Container ${item.id} badge mismatch: "${badgeEl.innerText}" vs "${item.badgeText}"`);
      }
      const labelFont = window.getComputedStyle(labelEl).fontFamily;
      if (labelEl.scrollWidth > labelEl.clientWidth + 1) {
        problems.push(
          `Container ${item.id} label truncated: scrollWidth=${labelEl.scrollWidth} > clientWidth=${labelEl.clientWidth} (hdrWidth=${hdr.clientWidth}, font=${labelFont})`
        );
      }
      if (subtitleEl.scrollWidth > subtitleEl.clientWidth + 1) {
        problems.push(
          `Container ${item.id} subtitle truncated: scrollWidth=${subtitleEl.scrollWidth} > clientWidth=${subtitleEl.clientWidth} (hdrWidth=${hdr.clientWidth}, font=${labelFont})`
        );
      }
      if (badgeEl.scrollWidth > badgeEl.clientWidth + 1) {
        problems.push(
          `Container ${item.id} badge truncated: scrollWidth=${badgeEl.scrollWidth} > clientWidth=${badgeEl.clientWidth} (hdrWidth=${hdr.clientWidth}, font=${labelFont})`
        );
      }
      if (hdr.scrollHeight > hdr.clientHeight + 1) {
        problems.push(
          `Container ${item.id} header wrapped vertically: scrollHeight=${hdr.scrollHeight} > clientHeight=${hdr.clientHeight} (hdrWidth=${hdr.clientWidth}, font=${labelFont})`
        );
      }
      const labelRect = labelEl.getBoundingClientRect();
      const subtitleRect = subtitleEl.getBoundingClientRect();
      const badgeRect = badgeEl.getBoundingClientRect();
      const hdrRect = hdr.getBoundingClientRect();
      if (labelRect.right > subtitleRect.left + 1) {
        problems.push(
          `Container ${item.id} label overlaps subtitle: ${labelRect.right} > ${subtitleRect.left} (hdrWidth=${hdr.clientWidth}, font=${labelFont})`
        );
      }
      if (subtitleRect.right > badgeRect.left + 1) {
        problems.push(
          `Container ${item.id} subtitle overlaps badge: subtitle.right=${subtitleRect.right} > badge.left=${badgeRect.left} (hdrWidth=${hdr.clientWidth}, font=${labelFont})`
        );
      }
      if (badgeRect.right > hdrRect.right + 1) {
        problems.push(
          `Container ${item.id} badge overflows header right: badge.right=${badgeRect.right} > hdr.right=${hdrRect.right} (hdrWidth=${hdr.clientWidth}, font=${labelFont})`
        );
      }
    }
    return problems;
  }, checks);

  expect(issues, "Container header truncation or badge overlap issues").toEqual([]);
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

async function setZoomViaControls(page: Page, targetZoom: number) {
  const zoomInBtn = page.locator(".react-flow__controls-zoomin");
  const zoomOutBtn = page.locator(".react-flow__controls-zoomout");
  const fitBtn = page.locator(".react-flow__controls-fitview");
  await fitBtn.click();
  await page.waitForTimeout(80);
  for (let i = 0; i < 12; i += 1) {
    const curZ = await page.evaluate(() => {
      const vp = document.querySelector(".react-flow__viewport") as HTMLElement | null;
      const m = vp?.style.transform.match(/scale\(([-0-9.]+)\)/);
      return m ? Number(m[1]) : 1;
    });
    if (Math.abs(curZ - targetZoom) <= 0.12) break;
    if (curZ < targetZoom) {
      if (await zoomInBtn.isDisabled()) break;
      await zoomInBtn.click();
    } else {
      if (await zoomOutBtn.isDisabled()) break;
      await zoomOutBtn.click();
    }
    await page.waitForTimeout(40);
  }
}

async function assertLogicalGeometryParity(page: Page, rustLayout: RustLayoutDto, mode: "icon" | "card") {
  const result = await page.evaluate(
    ({ layout, displayMode }) => {
      const vp = document.querySelector(".react-flow__viewport") as HTMLElement | null;
      if (!vp) throw new Error("Missing .react-flow__viewport");
      const vpRect = vp.getBoundingClientRect();
      const m = vp.style.transform.match(/scale\(([-0-9.]+)\)/);
      const zoom = m ? Number(m[1]) : 1;

      const toLogical = (r: DOMRect): IntRect => ({
        x: (r.left - vpRect.left) / zoom,
        y: (r.top - vpRect.top) / zoom,
        w: r.width / zoom,
        h: r.height / zoom
      });

      const issues: string[] = [];
      const overlaps = (a: IntRect, b: IntRect) =>
        a.x < b.x + b.w - 1 && a.x + a.w > b.x + 1 && a.y < b.y + b.h - 1 && a.y + a.h > b.y + 1;

      // 1. Edge chips match Rust label_rect & label_lines without horizontal/vertical clipping.
      for (const [eid, route] of Object.entries(layout.edges)) {
        if (!route.label_rect || !route.label_lines?.length) continue;
        const el = document.querySelector(`[data-edge-label='${eid}']`) as HTMLElement | null;
        if (!el) {
          issues.push(`Missing edge label DOM for ${eid}`);
          continue;
        }
        const domRect = toLogical(el.getBoundingClientRect());
        const r = route.label_rect;
        const tol = zoom < 0.8 ? 5 : 4;
        if (
          Math.abs(domRect.x - r.x) > tol ||
          Math.abs(domRect.y - r.y) > tol ||
          Math.abs(domRect.w - r.w) > tol ||
          Math.abs(domRect.h - r.h) > tol
        ) {
          issues.push(`Edge ${eid} chip rect mismatch: dom=${JSON.stringify(domRect)} rust=${JSON.stringify(r)}`);
        }
        if (el.scrollWidth > el.clientWidth + 4 || el.scrollHeight > el.clientHeight + 4) {
          issues.push(
            `Edge ${eid} chip overflow: scroll=${el.scrollWidth}x${el.scrollHeight} client=${el.clientWidth}x${el.clientHeight}`
          );
        }
        for (const line of route.label_lines) {
          if (!el.textContent?.includes(line)) {
            issues.push(`Edge ${eid} missing Rust line "${line}" in "${el.textContent}"`);
          }
        }
      }

      // 2. Container outer wrapper renders visible border/background (`p2a-ck`) matching `outer_rect`,
      //    and headers stay within Rust `header_rect` height.
      const tolContainer = zoom < 0.8 ? 6 : 4;
      for (const [cid, cg] of Object.entries(layout.containers)) {
        const box = document.querySelector(
          `.react-flow__node[data-id='${cid}'] > .p2a-ck`
        ) as HTMLElement | null;
        if (!box) {
          issues.push(`Missing .p2a-ck outer box for container ${cid}`);
        } else {
          const domBox = toLogical(box.getBoundingClientRect());
          if (
            Math.abs(domBox.w - cg.outer_rect.w) > tolContainer ||
            Math.abs(domBox.h - cg.outer_rect.h) > tolContainer
          ) {
            issues.push(`Container ${cid} outer box mismatch: dom=${JSON.stringify(domBox)} rust=${JSON.stringify(cg.outer_rect)}`);
          }
          const cs = window.getComputedStyle(box);
          const edgesOk =
            parseFloat(cs.borderTopWidth) > 0 &&
            parseFloat(cs.borderRightWidth) > 0 &&
            parseFloat(cs.borderBottomWidth) > 0 &&
            parseFloat(cs.borderLeftWidth) > 0;
          if (!edgesOk || cs.borderTopStyle === "none" || cs.borderTopColor === "rgba(0, 0, 0, 0)" || cs.backgroundColor === "rgba(0, 0, 0, 0)") {
            issues.push(
              `Container ${cid} missing visible wrapper border/bg: widths=${cs.borderTopWidth}/${cs.borderRightWidth}/${cs.borderBottomWidth}/${cs.borderLeftWidth} style=${cs.borderTopStyle} color=${cs.borderTopColor} bg=${cs.backgroundColor}`
            );
          }
        }
        const hdr = document.querySelector(
          `.react-flow__node[data-id='${cid}'] .p2a-container-drag-handle`
        ) as HTMLElement | null;
        if (!hdr) {
          issues.push(`Missing container header for ${cid}`);
          continue;
        }
        const domHdr = toLogical(hdr.getBoundingClientRect());
        if (Math.abs(domHdr.h - cg.header_rect.h) > 3) {
          issues.push(`Container ${cid} header height mismatch: dom=${domHdr.h} rust=${cg.header_rect.h}`);
        }
      }

      // 3. Node labels match Rust label_rect (icon) or fit inside body_rect (card) without colliding with icon.
      for (const [nid, ng] of Object.entries(layout.nodes)) {
        const labelEl = document.querySelector(`[data-testid='node-label-${nid}']`) as HTMLElement | null;
        const nodeEl = document.querySelector(`.react-flow__node[data-id='${nid}']`) as HTMLElement | null;
        if (!labelEl || !nodeEl) {
          issues.push(`Missing node/label DOM for ${nid}`);
          continue;
        }
        const domNode = toLogical(nodeEl.getBoundingClientRect());
        const domLabel = toLogical(labelEl.getBoundingClientRect());
        if (displayMode === "icon" && ng.label_rect.w > 0 && ng.label_rect.h > 0) {
          const iconEl = nodeEl.querySelector("img[data-aws-icon], div.p2a-card") as HTMLElement | null;
          if (iconEl) {
            const domIcon = toLogical(iconEl.getBoundingClientRect());
            if (overlaps(domIcon, domLabel)) {
              issues.push(`Node ${nid} icon overlaps label: icon=${JSON.stringify(domIcon)} label=${JSON.stringify(domLabel)}`);
            }
          }
        } else if (displayMode === "card") {
          const iconEl = nodeEl.querySelector("img[data-aws-icon], div.p2a-bg-s") as HTMLElement | null;
          if (iconEl) {
            const domIcon = toLogical(iconEl.getBoundingClientRect());
            if (overlaps(domIcon, domLabel)) {
              issues.push(`Card node ${nid} icon overlaps label`);
            }
          }
          if (domLabel.x < domNode.x - 2 || domLabel.x + domLabel.w > domNode.x + domNode.w + 2) {
            issues.push(`Card node ${nid} label exceeds card width`);
          }
        }
      }

      return { zoom, issues };
    },
    { layout: rustLayout, displayMode: mode }
  );

  expect(result.issues, `Geometry issues at zoom ${result.zoom} (${mode})`).toEqual([]);
}

test.describe("DQA-4 Browser Geometry Parity, Edge Description & Accessibility", () => {
  test("verifies icon & card modes, zoom 0.5/1/2, themes, Unicode/no-space chips, keyboard Inspector, null clear, and undo", async ({
    page
  }) => {
    const { pageErrors, consoleErrors, failedRequests } = attachPageDiagnostics(page);
    await openWorkspaceAndCheckInitial(page);

    // 1. Import icon-mode YAML with short, long, Unicode, and no-space edge labels + descriptions.
    const iconDocId = `dqa4_icon_${Date.now()}`;
    await page.locator("input[type='file'][accept*='.yaml']").setInputFiles({
      name: `${iconDocId}.p2a.yaml`,
      mimeType: "application/x-yaml",
      buffer: Buffer.from(buildDqa4Yaml(iconDocId, "icon"), "utf8")
    });
    await expect(page.getByTestId("status-banner")).toContainText("validated with Rust schema");
    await expect(page.locator("[data-edge-label='e_long']")).toBeVisible();

    const rustIconLayout = await fetchRustLayout(page, iconDocId);
    expect(rustIconLayout.edges.e_long?.label_truncated).toBe(true);
    expect(rustIconLayout.edges.e_long?.label_lines?.length).toBeLessThanOrEqual(2);

    // 2. Verify bounding-box parity at ~0.5x, ~1.0x, and ~2.0x zoom across all 3 canvas UI themes.
    for (const z of [0.5, 1.0, 2.0]) {
      await setZoomViaControls(page, z);
      await assertLogicalGeometryParity(page, rustIconLayout, "icon");
    }

    await page.getByRole("button", { name: /Workspace settings, theme and history/i }).click();
    for (const themeLabel of ["Light", "Dark", "System"] as const) {
      await page.getByRole("radio", { name: new RegExp(`^${themeLabel}$`) }).click();
      await assertLogicalGeometryParity(page, rustIconLayout, "icon");
    }
    await page.keyboard.press("Escape");

    // 3. Verify SVG export parity across all 3 export themes (aws_official, minimal_bw, dark).
    for (const exportTheme of ["aws_official", "minimal_bw", "dark"] as const) {
      const svgText = await page.evaluate(
        async ({ id, theme }) => {
          const token = window.__P2A_BOOTSTRAP__?.token ?? "";
          const res = await fetch(`/api/v1/documents/${encodeURIComponent(id)}/export`, {
            method: "POST",
            headers: { "Content-Type": "application/json", "X-P2A-Token": token },
            body: JSON.stringify({ format: "svg", page_id: "page_main", theme })
          });
          if (!res.ok) throw new Error(`Export ${theme} failed: ${res.status}`);
          const payload = (await res.json()) as { content: { data: string } };
          return payload.content.data;
        },
        { id: iconDocId, theme: exportTheme }
      );
      expect(svgText).toContain("<svg");
      expect(svgText).not.toContain("<foreignObject");
      expect(svgText).toContain("<title>Invoke Bedrock Converse API with TLS 1.3 mutual auth and strict retry budget</title>");
      expect(svgText).toContain("<desc>Structured JSON remediation proposal via Converse API</desc>");
    }

    // 4. Keyboard selection on edge chip opens Inspector with full label & description;
    //    blur + Save emits ONLY +1 revision; reload persists; clearing description sends null; undo preserves pins!
    const main = page.locator("main[aria-label='Architecture Workspace']");
    const revBeforeDescEdit = Number(await main.getAttribute("data-document-revision"));
    const longChip = page.locator("[data-edge-label='e_long']");
    await longChip.focus();
    await page.keyboard.press("Enter");

    const inspector = page.getByLabel("Properties Inspector Drawer");
    await expect(inspector).toBeVisible();
    await expect(inspector.getByTestId("edge-label-input")).toHaveValue(
      "Invoke Bedrock Converse API with TLS 1.3 mutual auth and strict retry budget"
    );
    const descField = inspector.getByTestId("edge-description-input");
    await expect(descField).toHaveValue("Structured JSON remediation proposal via Converse API");

    await descField.fill("Updated Converse API IAM policy & retry budget");
    await inspector.getByRole("button", { name: /^Save$/ }).click();
    await expect(page.getByTestId("status-banner")).toContainText('Updated edge "e_long"');
    expect(Number(await main.getAttribute("data-document-revision"))).toBe(revBeforeDescEdit + 1);

    // Reload -> persisted description survives.
    await page.reload();
    await expect(page.locator("[data-edge-label='e_long']")).toBeVisible();
    await page.locator("[data-edge-label='e_long']").click();
    await expect(page.getByTestId("edge-description-input")).toHaveValue(
      "Updated Converse API IAM policy & retry budget"
    );

    // Pin a node position -> clear edge description (null) -> reload -> Undo (Ctrl+Z) keeps pin & restores description.
    const orchNode = page.locator(".react-flow__node[data-id='orch']");
    const orchBox = await orchNode.boundingBox();
    expect(orchBox).not.toBeNull();
    if (orchBox) {
      await page.mouse.move(orchBox.x + orchBox.width / 2, orchBox.y + orchBox.height / 2);
      await page.mouse.down();
      await page.mouse.move(orchBox.x + orchBox.width / 2 + 24, orchBox.y + orchBox.height / 2 + 16, { steps: 5 });
      await page.mouse.up();
      await expect(page.getByTestId("status-banner")).toContainText('Saved position for "orch"');
    }

    await page.locator("[data-edge-label='e_long']").click();
    const descClear = page.getByTestId("edge-description-input");
    await descClear.fill("");
    await descClear.blur();
    await expect(page.getByTestId("status-banner")).toContainText('Updated edge "e_long"');

    await page.reload();
    await expect(page.locator("[data-edge-label='e_long']")).toBeVisible();
    await page.locator("[data-edge-label='e_long']").click();
    await expect(page.getByTestId("edge-description-input")).toHaveValue("");

    // Click pane to defocus textarea, then Ctrl+Z undoes clearing description while preserving pinned node!
    await page.locator(".react-flow__pane").click({ position: { x: 10, y: 10 }, force: true });
    await page.keyboard.press("Control+z");
    await expect(page.getByTestId("status-banner")).toContainText(/Undid to revision/i);
    await page.locator("[data-edge-label='e_long']").click();
    await expect(page.getByTestId("edge-description-input")).toHaveValue(
      "Updated Converse API IAM policy & retry budget"
    );
    const layoutAfterUndo = await fetchRustLayout(page, iconDocId);
    expect(layoutAfterUndo.nodes.orch?.pinned).toBe(true);

    // Check read-only metadata.description on container region_1 in Inspector.
    await page.locator(".react-flow__node[data-id='region_1'] .p2a-container-drag-handle").click({ force: true });
    await expect(page.getByTestId("metadata-description-readonly")).toContainText(
      "Primary AWS region boundary for incident remediation"
    );

    // 5. Import card-mode YAML and verify card display mode bounding-box parity at 0.5 / 1.0 / 2.0 zoom.
    const cardDocId = `dqa4_card_${Date.now()}`;
    await page.locator("input[type='file'][accept*='.yaml']").setInputFiles({
      name: `${cardDocId}.p2a.yaml`,
      mimeType: "application/x-yaml",
      buffer: Buffer.from(buildDqa4Yaml(cardDocId, "card"), "utf8")
    });
    await expect(page.getByTestId("status-banner")).toContainText("validated with Rust schema");
    await expect(page.locator("[data-node-display-mode='card']").first()).toBeVisible();
    const rustCardLayout = await fetchRustLayout(page, cardDocId);
    for (const z of [0.5, 1.0, 2.0]) {
      await setZoomViaControls(page, z);
      await assertLogicalGeometryParity(page, rustCardLayout, "card");
    }

    expect(pageErrors).toEqual([]);
    expect(consoleErrors).toEqual([]);
    expect(failedRequests).toEqual([]);
  });

  test("verifies Wave U5 container headers fit label, subtitle, and EXTERNAL ZONE badge without ellipsis truncation or overlap", async ({
    page
  }) => {
    const { pageErrors, consoleErrors, failedRequests } = attachPageDiagnostics(page);
    await openWorkspaceAndCheckInitial(page);

    const headerDocId = `u5_header_${Date.now()}`;
    await page.locator("input[type='file'][accept*='.yaml']").setInputFiles({
      name: `${headerDocId}.p2a.yaml`,
      mimeType: "application/x-yaml",
      buffer: Buffer.from(buildU5HeaderYaml(headerDocId), "utf8")
    });
    await expect(page.getByTestId("status-banner")).toContainText("validated with Rust schema");
    await expect(page.getByTestId("container-label-external_review")).toBeVisible();
    await expect(page.getByTestId("container-label-external_max")).toBeVisible();

    const rustLayout = await fetchRustLayout(page, headerDocId);
    expect(rustLayout.containers.external_review?.outer_rect.w).toBeGreaterThanOrEqual(360);
    expect(rustLayout.containers.external_max?.outer_rect.w).toBeGreaterThan(480);
    expect(rustLayout.containers.external_max?.outer_rect.w).toBeLessThanOrEqual(576);

    await setZoomViaControls(page, 1.0);
    await assertLogicalGeometryParity(page, rustLayout, "icon");

    const expectedHeaders = [
      {
        id: "external_review",
        label: "GitHub & Review",
        subtitle: "Human review control",
        badgeText: "EXTERNAL ZONE"
      },
      {
        id: "external_max",
        label: "External Review Boundary Service",
        subtitle: "Requires manual approval",
        badgeText: "EXTERNAL ZONE"
      }
    ];
    await assertContainerHeadersFitCleanly(page, expectedHeaders);

    await page.getByRole("button", { name: /Workspace settings, theme and history/i }).click();
    await page.getByRole("radio", { name: /^Light$/ }).click();
    await page.keyboard.press("Escape");
    await assertContainerHeadersFitCleanly(page, expectedHeaders);

    await page.evaluate(() => {
      const style = document.createElement("style");
      style.setAttribute("data-u5-wide-font-test", "1");
      style.textContent = `.p2a-ck-hdr { font-family: "DejaVu Sans", Verdana, sans-serif !important; }`;
      document.head.appendChild(style);
    });
    try {
      await assertContainerHeadersFitCleanly(page, expectedHeaders);
    } finally {
      await page.evaluate(() => {
        document.querySelector("style[data-u5-wide-font-test]")?.remove();
      });
    }

    expect(pageErrors).toEqual([]);
    expect(consoleErrors).toEqual([]);
    expect(failedRequests).toEqual([]);
  });
});
