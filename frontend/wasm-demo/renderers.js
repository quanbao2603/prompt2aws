/**
 * Pure DOM renderers for Validation, Safe Blob SVG Preview, Layout JSON,
 * Draw.io XML, Mermaid, Terraform HCL, Offline Pricing, and Simulation tabs.
 */

import { AWS_REGIONS } from "./samples.js";
import { renderEdgeInspector } from "./edge_inspector.js";
import {
  clearEl,
  createButton,
  createCodeBlock,
  createErrorBox,
  createMetricGrid,
  createPill,
  el,
  prettyJson,
  severityVariant
} from "./dom.js";

export function createDocumentScopeBanner(tabLabel, knownPages) {
  const count = Array.isArray(knownPages) ? knownPages.length : 0;
  const pageText = count > 1 ? `all ${count} pages in document` : "full architecture document";
  const banner = el("div", "scope-banner");
  banner.append(createPill("Document-Wide Scope", "neutral"));
  banner.append(
    el(
      "span",
      "muted",
      `${tabLabel} operates across ${pageText} (not filtered by Page Selector).`
    )
  );
  return banner;
}

function appendWarnings(stack, warnings) {
  if (!Array.isArray(warnings) || warnings.length === 0) return;
  const box = el("div", "panel-card");
  const list = el("div", "item-list");
  for (const w of warnings) {
    const row = el("div", "issue-warn");
    row.append(el("strong", "", `[${w.code || "EXPORT_WARNING"}] `));
    row.append(document.createTextNode(String(w.message || "")));
    list.append(row);
  }
  box.append(list);
  stack.append(box);
}

let activeSvgBlobUrl = null;

export function revokeActiveSvgUrl() {
  if (activeSvgBlobUrl) {
    URL.revokeObjectURL(activeSvgBlobUrl);
    activeSvgBlobUrl = null;
  }
}

export function renderBootError(issuesEl, err) {
  clearEl(issuesEl);
  const row = el("div", "issue-err");
  row.append(document.createTextNode("WASM bundle not built yet. Run "));
  row.append(el("code", "", "./scripts/build-wasm-demo.ps1"));
  row.append(document.createTextNode(" then serve "));
  row.append(el("code", "", "frontend/wasm-demo"));
  row.append(document.createTextNode(` via HTTP. (${String(err)})`));
  issuesEl.append(row);
}

export function renderIssuesBox(issuesEl, val) {
  clearEl(issuesEl);
  if (!val) {
    issuesEl.append(el("div", "muted", "Validation pending..."));
    return;
  }
  if (!val.ok && val.message) {
    const row = el("div", "issue-err");
    row.append(el("strong", "", val.code || "ERROR"));
    row.append(document.createTextNode(`: ${val.message}`));
    issuesEl.append(row);
    return;
  }
  const issues = Array.isArray(val.issues) ? val.issues : [];
  if (issues.length === 0) {
    issuesEl.append(el("div", "issue-ok", "Validation PASS: 0 errors, 0 warnings."));
    return;
  }
  for (const issue of issues) {
    const cls = issue.severity === "error" ? "issue-err" : "issue-warn";
    const row = el("div", cls);
    row.append(el("strong", "", `[${issue.code || "ISSUE"}] `));
    row.append(document.createTextNode(String(issue.message || "")));
    issuesEl.append(row);
  }
}

export function renderSvgTab(container, res, layoutRes, state, zoom, onSelectEdge) {
  clearEl(container);
  revokeActiveSvgUrl();

  if (!res || !res.ok || !res.data) {
    container.append(
      createErrorBox(
        res?.code || "SVG_UNAVAILABLE",
        res?.message || "No SVG rendered (fix validation errors first)."
      )
    );
    return;
  }

  const stack = el("div", "panel-stack");
  const metaBar = el("div", "panel-toolbar");
  metaBar.append(createPill("Safe Blob URL Render", "ok"));
  if (res.page_id || state?.activePageId) {
    metaBar.append(createPill(`Page: ${res.page_id || state.activePageId}`, "neutral"));
  }
  if (res.fidelity) {
    metaBar.append(createPill(`Fidelity: ${res.fidelity}`, "neutral"));
  }
  if (res.provenance?.engine_version) {
    metaBar.append(el("span", "muted", `Engine: ${res.provenance.engine_version}`));
  }
  stack.append(metaBar);
  appendWarnings(stack, res.warnings);

  const blob = new Blob([res.data], { type: "image/svg+xml;charset=utf-8" });
  const url = URL.createObjectURL(blob);
  activeSvgBlobUrl = url;

  const stage = el("div");
  stage.id = "svg-stage";
  stage.style.transform = `scale(${zoom})`;

  const img = document.createElement("img");
  img.className = "svg-preview-img";
  img.alt = "Rendered AWS architecture SVG preview";
  img.src = url;
  stage.append(img);

  const stageWrap = el("div");
  stageWrap.append(stage);
  stack.append(stageWrap);
  if (layoutRes) {
    stack.append(renderEdgeInspector(layoutRes, state, onSelectEdge));
  }
  container.append(stack);
}

export function renderValidationTab(container, res) {
  clearEl(container);
  if (!res) {
    container.append(el("p", "muted", "No validation result yet."));
    return;
  }
  const stack = el("div", "panel-stack");
  if (!res.ok && res.message) {
    stack.append(createErrorBox(res.code, res.message));
  } else {
    const issues = Array.isArray(res.issues) ? res.issues : [];
    const errors = issues.filter((i) => i.severity === "error").length;
    const warnings = issues.length - errors;
    stack.append(
      createMetricGrid([
        { label: "Status", value: res.ok ? "PASS" : "FAIL" },
        { label: "Errors", value: String(errors) },
        { label: "Warnings", value: String(warnings) },
        { label: "Contract", value: res.contract_version || "p2a-wasm/1" }
      ])
    );

    const listCard = el("div", "panel-card");
    const list = el("div", "item-list");
    if (issues.length === 0) {
      list.append(createPill("0 validation issues detected", "ok"));
    } else {
      for (const issue of issues) {
        const row = el("div", "item-row");
        const head = el("div", "item-head");
        head.append(createPill(issue.severity || "info", severityVariant(issue.severity)));
        head.append(el("strong", "", issue.code || "ISSUE"));
        if (issue.target_id) {
          head.append(el("span", "muted", `target: ${issue.target_id}`));
        }
        row.append(head, el("div", "", issue.message || ""));
        list.append(row);
      }
    }
    listCard.append(list);
    stack.append(listCard);
  }
  stack.append(createCodeBlock(prettyJson(res)));
  container.append(stack);
}

export function renderLayoutTab(container, res, state, onSelectEdge) {
  clearEl(container);
  if (!res || !res.ok) {
    container.append(createErrorBox(res?.code || "LAYOUT_ERROR", res?.message || "Layout unavailable."));
    return;
  }
  const layouts = Array.isArray(res.layouts) ? res.layouts : [];
  const totalNodes = layouts.reduce((acc, p) => acc + (Array.isArray(p.nodes) ? p.nodes.length : Object.keys(p.nodes || {}).length), 0);
  const totalContainers = layouts.reduce(
    (acc, p) => acc + (Array.isArray(p.containers) ? p.containers.length : Object.keys(p.containers || {}).length),
    0
  );
  const totalEdges = layouts.reduce((acc, p) => acc + (Array.isArray(p.edges) ? p.edges.length : Object.keys(p.edges || {}).length), 0);

  const stack = el("div", "panel-stack");
  stack.append(
    createMetricGrid([
      { label: "Active Page", value: layouts[0]?.page_id || state?.activePageId || String(layouts.length) },
      { label: "Containers", value: String(totalContainers) },
      { label: "Nodes", value: String(totalNodes) },
      { label: "Routed Edges", value: String(totalEdges) }
    ])
  );
  stack.append(renderEdgeInspector(res, state, onSelectEdge));
  stack.append(createCodeBlock(prettyJson(res)));
  container.append(stack);
}

export function renderExportTextTab(container, res, formatLabel) {
  clearEl(container);
  if (!res || !res.ok) {
    container.append(
      createErrorBox(res?.code || "EXPORT_ERROR", res?.message || `${formatLabel} export unavailable.`)
    );
    return;
  }
  const stack = el("div", "panel-stack");
  const bar = el("div", "panel-toolbar");
  bar.append(createPill(`${formatLabel} Export OK`, "ok"));
  if (res.page_id) bar.append(createPill(`Page: ${res.page_id}`, "neutral"));
  if (res.fidelity) bar.append(createPill(`Fidelity: ${res.fidelity}`, "neutral"));
  if (res.provenance?.catalog_content_hash) {
    bar.append(el("span", "muted", `Catalog: ${res.provenance.catalog_content_hash.slice(0, 16)}...`));
  }
  stack.append(bar);
  appendWarnings(stack, res.warnings);
  stack.append(createCodeBlock(res.data || ""));
  container.append(stack);
}

export function renderTerraformTab(container, res, state, actions) {
  clearEl(container);
  if (!res || !res.ok) {
    container.append(
      createErrorBox(res?.code || "TERRAFORM_ERROR", res?.message || "Terraform generation unavailable.")
    );
    return;
  }
  const files = res.bundle?.files || {};
  const fileNames = Object.keys(files);
  const activeFile = fileNames.includes(state.activeTfFile) ? state.activeTfFile : fileNames[0] || "";
  const stack = el("div", "panel-stack");
  stack.append(createDocumentScopeBanner("Terraform HCL", state.knownPages));

  const bar = el("div", "panel-toolbar");
  for (const name of fileNames) {
    const cls = name === activeFile ? "subtle active" : "subtle";
    bar.append(createButton(name, cls, () => actions.onSelectFile(name)));
  }
  if (files["main.tf"]) {
    bar.append(createButton("Send main.tf -> HCL Validator", "secondary", () => actions.onSendToHcl(files["main.tf"])));
    bar.append(createButton("Send main.tf -> Drift Compare", "secondary", () => actions.onSendToDrift(files["main.tf"])));
  }
  stack.append(bar);
  stack.append(createCodeBlock(activeFile ? files[activeFile] : prettyJson(res.bundle)));
  container.append(stack);
}

export function renderPricingTab(container, res, state, onRunPricing) {
  clearEl(container);
  const stack = el("div", "panel-stack");
  stack.append(createDocumentScopeBanner("Offline Pricing", state.knownPages));
  const toolbar = el("div", "panel-toolbar");

  const regionLabel = el("label", "", "AWS Region:");
  const regionSelect = el("select");
  for (const r of AWS_REGIONS) {
    const opt = el("option", "", r);
    opt.value = r;
    if (r === state.pricingRegion) opt.selected = true;
    regionSelect.append(opt);
  }
  regionSelect.addEventListener("change", () => onRunPricing(regionSelect.value));
  regionLabel.append(regionSelect);
  toolbar.append(regionLabel);
  toolbar.append(createButton("Recalculate Cost", "primary", () => onRunPricing(regionSelect.value)));
  stack.append(toolbar);

  if (!res || !res.ok) {
    stack.append(createErrorBox(res?.code || "PRICING_ERROR", res?.message || "Pricing unavailable."));
    container.append(stack);
    return;
  }

  const report = res.report || {};
  const fmtUsd = (n) => (typeof n === "number" ? `$${n.toFixed(2)}` : "$0.00");
  stack.append(
    createMetricGrid([
      { label: "Estimated / Month", value: fmtUsd(report.total_monthly_usd_est) },
      { label: "Min / Month", value: fmtUsd(report.total_monthly_usd_min) },
      { label: "Max / Month", value: fmtUsd(report.total_monthly_usd_max) },
      { label: "Region", value: report.region || state.pricingRegion }
    ])
  );

  const items = Array.isArray(report.line_items) ? report.line_items : [];
  if (items.length > 0) {
    const card = el("div", "panel-card");
    const table = el("table", "data-table");
    const thead = el("thead");
    const hrow = el("tr");
    for (const h of ["Node", "Service", "Est. USD/mo", "Assumption"]) {
      hrow.append(el("th", "", h));
    }
    thead.append(hrow);
    table.append(thead);

    const tbody = el("tbody");
    for (const item of items) {
      const tr = el("tr");
      tr.append(
        el("td", "", item.label || item.node_id),
        el("td", "", item.service_key || ""),
        el("td", "", fmtUsd(item.monthly_usd_est)),
        el("td", "", item.assumption || "")
      );
      tbody.append(tr);
    }
    table.append(tbody);
    card.append(table);
    stack.append(card);
  }
  stack.append(createCodeBlock(prettyJson(report)));
  container.append(stack);
}

export function renderSimulationTab(container, res, state, onRunSimulation) {
  clearEl(container);
  const stack = el("div", "panel-stack");
  stack.append(createDocumentScopeBanner("Discrete-Event Simulation", state.knownPages));
  const toolbar = el("div", "panel-toolbar");

  const seedLabel = el("label", "", "Seed:");
  const seedInput = el("input");
  seedInput.type = "number";
  seedInput.min = "0";
  seedInput.value = String(state.simSeed);
  seedLabel.append(seedInput);

  const eventsLabel = el("label", "", "Max Events:");
  const eventsInput = el("input");
  eventsInput.type = "number";
  eventsInput.min = "100";
  eventsInput.max = "500000";
  eventsInput.step = "1000";
  eventsInput.value = String(state.simMaxEvents);
  eventsLabel.append(eventsInput);

  toolbar.append(
    seedLabel,
    eventsLabel,
    createButton("Run Simulation", "primary", () => onRunSimulation(seedInput.value, eventsInput.value))
  );
  stack.append(toolbar);

  if (!res || !res.ok) {
    stack.append(createErrorBox(res?.code || "SIM_ERROR", res?.message || "Simulation unavailable."));
    container.append(stack);
    return;
  }
  const prov = res.provenance || {};
  stack.append(
    createMetricGrid([
      { label: "Seed", value: String(state.simSeed) },
      { label: "Max Events", value: String(state.simMaxEvents) },
      { label: "Engine", value: prov.engine_version || "p2a-simulation" },
      { label: "Mode", value: "Pure Offline DES" }
    ])
  );
  stack.append(createCodeBlock(prettyJson({ provenance: res.provenance, run: res.run })));
  container.append(stack);
}
