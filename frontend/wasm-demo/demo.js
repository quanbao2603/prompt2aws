/**
 * Zero-backend interactive browser driver for `crates/p2a-wasm`.
 * Covers 11/11 exported `wasm_bindgen` functions with lazy per-tab execution,
 * defensive JSON parsing, and zero browser storage or HTML string injection.
 */

import { CANONICAL_SAMPLES, DEFAULT_DRIFT_HCL, DEFAULT_HCL_SAMPLE } from "./samples.js";
import { downloadText } from "./dom.js";
import {
  renderBootError,
  renderExportTextTab,
  renderIssuesBox,
  renderLayoutTab,
  renderPricingTab,
  renderSimulationTab,
  renderSvgTab,
  renderTerraformTab,
  renderValidationTab,
  revokeActiveSvgUrl
} from "./renderers.js";
import { renderDriftTab, renderIacValidateTab, renderReviewTab } from "./governance_renderers.js";

let wasm = null;
let inputRevision = 0;

const state = {
  activeTab: "svg",
  zoom: 1.0,
  activeTfFile: "main.tf",
  rawHcl: DEFAULT_HCL_SAMPLE,
  reviewBudget: "",
  strictGuardrails: false,
  reviewViewMode: "findings",
  driftSourceKind: "terraform",
  driftSourceId: "demo-tf",
  driftContent: DEFAULT_DRIFT_HCL,
  pricingRegion: "us-east-1",
  simSeed: 42,
  simMaxEvents: 50000
};

const cache = new Map();

const yamlEl = document.getElementById("yaml-input");
const sampleEl = document.getElementById("sample-select");
const strictEl = document.getElementById("strict-aws");
const issuesEl = document.getElementById("issues-box");
const viewportEl = document.getElementById("viewport");
const statusLeftEl = document.getElementById("status-left");
const statusRightEl = document.getElementById("status-right");

function syncSampleOptions() {
  const existing = new Set(Array.from(sampleEl.options, (o) => o.value));
  for (const s of CANONICAL_SAMPLES) {
    if (existing.has(s.id)) continue;
    const opt = document.createElement("option");
    opt.value = s.id;
    opt.textContent = s.label;
    sampleEl.append(opt);
  }
}

function parseWasmJson(raw, fnName) {
  try {
    const parsed = JSON.parse(raw);
    if (parsed && typeof parsed === "object") return parsed;
    return { ok: false, code: "WASM_INVALID_RESPONSE", message: `${fnName} returned non-object JSON.` };
  } catch (err) {
    return {
      ok: false,
      code: "WASM_JSON_PARSE_ERROR",
      message: `Failed to parse JSON from ${fnName}: ${String(err)}`
    };
  }
}

function cachedWasm(cacheKey, signature, fnName, callFn) {
  const entry = cache.get(cacheKey);
  if (entry && entry.signature === signature) {
    return { result: entry.result, cached: true, elapsedMs: 0 };
  }
  const t0 = performance.now();
  let result;
  try {
    result = parseWasmJson(callFn(), fnName);
  } catch (err) {
    result = { ok: false, code: "WASM_CALL_ERROR", message: `${fnName} threw: ${String(err)}` };
  }
  const elapsedMs = performance.now() - t0;
  cache.set(cacheKey, { signature, result });
  return { result, cached: false, elapsedMs };
}

function toSafeBigInt(raw, fallback, minVal, maxVal) {
  const parsed = Number.parseInt(String(raw), 10);
  if (!Number.isFinite(parsed)) return fallback;
  return BigInt(Math.min(maxVal, Math.max(minVal, Math.trunc(parsed))));
}

function ensureValidation() {
  const strictAws = Boolean(strictEl.checked);
  const out = cachedWasm("validation", `${inputRevision}:${strictAws}`, "wasm_validate_yaml", () =>
    wasm.wasm_validate_yaml(yamlEl.value, strictAws)
  );
  renderIssuesBox(issuesEl, out.result);
  return out;
}

const computeSvg = () =>
  cachedWasm("svg", String(inputRevision), "wasm_export_yaml(svg)", () =>
    wasm.wasm_export_yaml(yamlEl.value, "svg", undefined)
  );

const computeDrawio = () =>
  cachedWasm("drawio", String(inputRevision), "wasm_export_yaml(drawio)", () =>
    wasm.wasm_export_yaml(yamlEl.value, "drawio", undefined)
  );

const computeMermaid = () =>
  cachedWasm("mermaid", String(inputRevision), "wasm_export_yaml(mermaid)", () =>
    wasm.wasm_export_yaml(yamlEl.value, "mermaid", undefined)
  );

const computeLayout = () =>
  cachedWasm("layout", String(inputRevision), "wasm_layout_yaml", () =>
    wasm.wasm_layout_yaml(yamlEl.value, undefined)
  );

const computeTerraform = () =>
  cachedWasm("terraform", String(inputRevision), "wasm_generate_terraform", () =>
    wasm.wasm_generate_terraform(yamlEl.value)
  );

const computeIacValidation = () =>
  cachedWasm("iac_validate", String(inputRevision), "wasm_validate_iac", () =>
    wasm.wasm_validate_iac(yamlEl.value)
  );

const computeRawHclValidation = () =>
  cachedWasm("raw_hcl", `${state.rawHcl.length}:${state.rawHcl}`, "wasm_validate_hcl", () =>
    wasm.wasm_validate_hcl(state.rawHcl)
  );

function computeReview() {
  const rawBudget = String(state.reviewBudget || "").trim();
  const parsed = rawBudget === "" ? undefined : Number(rawBudget);
  const budgetArg = parsed !== undefined && Number.isFinite(parsed) && parsed >= 0 ? parsed : undefined;
  const sig = `${inputRevision}:${budgetArg ?? "none"}:${state.strictGuardrails}`;
  return cachedWasm("review", sig, "wasm_review_yaml", () =>
    wasm.wasm_review_yaml(yamlEl.value, budgetArg, Boolean(state.strictGuardrails))
  );
}

function computeDrift() {
  const kind = state.driftSourceKind || "terraform";
  const sourceId = (state.driftSourceId || "demo-tf").trim() || "demo-tf";
  const content = state.driftContent || "";
  const sig = `${inputRevision}:${kind}:${sourceId}:${content.length}:${content}`;
  return cachedWasm("drift", sig, "wasm_compare_iac", () =>
    wasm.wasm_compare_iac(yamlEl.value, kind, sourceId, content)
  );
}

function computePricing() {
  const region = state.pricingRegion || "us-east-1";
  return cachedWasm("pricing", `${inputRevision}:${region}`, "wasm_estimate_cost", () =>
    wasm.wasm_estimate_cost(yamlEl.value, region)
  );
}

function computeSimulation() {
  const seed = toSafeBigInt(state.simSeed, 42n, 0, 1_000_000_000);
  const maxEvents = toSafeBigInt(state.simMaxEvents, 50000n, 100, 500_000);
  return cachedWasm("simulation", `${inputRevision}:${seed}:${maxEvents}`, "wasm_simulate_yaml", () =>
    wasm.wasm_simulate_yaml(yamlEl.value, seed, maxEvents)
  );
}

function selectTab(tabId) {
  state.activeTab = tabId;
  document.querySelectorAll(".tab-btn").forEach((btn) => {
    const active = btn.getAttribute("data-tab") === tabId;
    btn.classList.toggle("active", active);
    btn.setAttribute("aria-selected", active ? "true" : "false");
  });
  runActiveTab(false);
}

function loadGeneratedTfMain(onLoaded) {
  const tfOut = computeTerraform();
  const mainTf = tfOut.result?.bundle?.files?.["main.tf"];
  if (mainTf) {
    onLoaded(mainTf);
  } else {
    statusLeftEl.textContent = "Engine: p2a-wasm/1 · Unable to generate main.tf from current YAML";
  }
}

function runActiveTab(force = false) {
  if (!wasm) return;
  if (force) {
    inputRevision += 1;
    cache.clear();
  }

  const valOut = ensureValidation();
  if (state.activeTab !== "svg") revokeActiveSvgUrl();

  let tabOut = { elapsedMs: 0, cached: true };
  if (state.activeTab === "svg") {
    tabOut = computeSvg();
    renderSvgTab(viewportEl, tabOut.result, state.zoom);
  } else if (state.activeTab === "layout") {
    tabOut = computeLayout();
    renderLayoutTab(viewportEl, tabOut.result);
  } else if (state.activeTab === "validation") {
    tabOut = valOut;
    renderValidationTab(viewportEl, valOut.result);
  } else if (state.activeTab === "drawio") {
    tabOut = computeDrawio();
    renderExportTextTab(viewportEl, tabOut.result, "Draw.io XML");
  } else if (state.activeTab === "mermaid") {
    tabOut = computeMermaid();
    renderExportTextTab(viewportEl, tabOut.result, "Mermaid");
  } else if (state.activeTab === "terraform") {
    tabOut = computeTerraform();
    renderTerraformTab(viewportEl, tabOut.result, state, {
      onSelectFile: (fileName) => {
        state.activeTfFile = fileName;
        runActiveTab(false);
      },
      onSendToHcl: (hclText) => {
        state.rawHcl = hclText;
        cache.delete("raw_hcl");
        selectTab("iac_validate");
      },
      onSendToDrift: (hclText) => {
        state.driftSourceKind = "terraform";
        state.driftSourceId = `${sampleEl.value}-generated`;
        state.driftContent = hclText;
        cache.delete("drift");
        selectTab("drift");
      }
    });
  } else if (state.activeTab === "iac_validate") {
    const iacOut = computeIacValidation();
    const hclOut = computeRawHclValidation();
    tabOut = { elapsedMs: iacOut.elapsedMs + hclOut.elapsedMs, cached: iacOut.cached && hclOut.cached };
    const applyRawHcl = (text) => {
      state.rawHcl = text;
      cache.delete("raw_hcl");
      runActiveTab(false);
    };
    renderIacValidateTab(viewportEl, iacOut.result, hclOut.result, state, {
      onRawHclDraftChange: (text) => {
        state.rawHcl = text;
      },
      onValidateRawHcl: applyRawHcl,
      onSetRawHcl: applyRawHcl,
      onLoadGeneratedIntoHcl: () => loadGeneratedTfMain(applyRawHcl)
    });
  } else if (state.activeTab === "review") {
    tabOut = computeReview();
    renderReviewTab(viewportEl, tabOut.result, state, {
      onRunReview: (budget, strict) => {
        state.reviewBudget = String(budget || "").trim();
        state.strictGuardrails = Boolean(strict);
        cache.delete("review");
        runActiveTab(false);
      },
      onSwitchReviewMode: (mode) => {
        state.reviewViewMode = mode;
        runActiveTab(false);
      }
    });
  } else if (state.activeTab === "drift") {
    tabOut = computeDrift();
    const applyDrift = (kind, id, content) => {
      state.driftSourceKind = kind;
      state.driftSourceId = id;
      state.driftContent = content;
      cache.delete("drift");
      runActiveTab(false);
    };
    renderDriftTab(viewportEl, tabOut.result, state, {
      onDriftDraftChange: (text) => {
        state.driftContent = text;
      },
      onDriftMetaChange: (kind, id) => {
        state.driftSourceKind = kind;
        state.driftSourceId = id;
      },
      onRunDrift: applyDrift,
      onSetDriftPreset: applyDrift,
      onLoadGeneratedIntoDrift: () =>
        loadGeneratedTfMain((mainTf) => applyDrift("terraform", `${sampleEl.value}-tf`, mainTf))
    });
  } else if (state.activeTab === "pricing") {
    tabOut = computePricing();
    renderPricingTab(viewportEl, tabOut.result, state, (region) => {
      state.pricingRegion = region;
      cache.delete("pricing");
      runActiveTab(false);
    });
  } else if (state.activeTab === "simulation") {
    tabOut = computeSimulation();
    renderSimulationTab(viewportEl, tabOut.result, state, (seed, maxEvents) => {
      const s = Number.parseInt(String(seed), 10);
      const m = Number.parseInt(String(maxEvents), 10);
      state.simSeed = Number.isFinite(s) && s >= 0 ? s : 42;
      state.simMaxEvents = Number.isFinite(m) && m >= 100 ? m : 50000;
      cache.delete("simulation");
      runActiveTab(false);
    });
  }

  const totalMs = (valOut.elapsedMs + tabOut.elapsedMs).toFixed(1);
  const modeLabel = valOut.cached && tabOut.cached ? "cached" : `${totalMs} ms`;
  statusLeftEl.textContent = `Engine: p2a-wasm/1 · Active tab: ${state.activeTab} (lazy · ${modeLabel})`;
}

function loadSample(sampleId) {
  if (!wasm) return;
  try {
    yamlEl.value = wasm.wasm_sample_yaml(sampleId);
  } catch (err) {
    renderBootError(issuesEl, err);
    return;
  }
  inputRevision += 1;
  cache.clear();
  runActiveTab(false);
}

function updateZoom(nextZoom) {
  state.zoom = nextZoom;
  statusRightEl.textContent = `Zoom: ${Math.round(state.zoom * 100)}%`;
  const stage = document.getElementById("svg-stage");
  if (stage) stage.style.transform = `scale(${state.zoom})`;
  else if (state.activeTab === "svg") runActiveTab(false);
}

function downloadArtifact(computeFn, fileName, mimeType, extractFn, label) {
  if (!wasm) return;
  const out = computeFn();
  const payload = extractFn(out.result);
  if (payload) {
    downloadText(fileName, payload, mimeType);
  } else {
    statusLeftEl.textContent = `Download ${label} skipped: ${out.result?.message || "fix validation errors first"}`;
  }
}

async function boot() {
  syncSampleOptions();
  try {
    const mod = await import("./pkg/p2a_wasm.js");
    await mod.default();
    wasm = mod;
    loadSample(sampleEl.value);
  } catch (err) {
    renderBootError(issuesEl, err);
  }
}

sampleEl.addEventListener("change", () => loadSample(sampleEl.value));
yamlEl.addEventListener("input", () => {
  inputRevision += 1;
});
strictEl.addEventListener("change", () => {
  inputRevision += 1;
  runActiveTab(false);
});
document.getElementById("btn-run").addEventListener("click", () => runActiveTab(true));
document.getElementById("btn-zoom-in").addEventListener("click", () =>
  updateZoom(Math.min(2.5, +(state.zoom + 0.15).toFixed(2)))
);
document.getElementById("btn-zoom-out").addEventListener("click", () =>
  updateZoom(Math.max(0.25, +(state.zoom - 0.15).toFixed(2)))
);
document.getElementById("btn-zoom-reset").addEventListener("click", () => updateZoom(1.0));
document.getElementById("btn-dl-svg").addEventListener("click", () =>
  downloadArtifact(computeSvg, `${sampleEl.value}.svg`, "image/svg+xml;charset=utf-8", (r) => r?.ok && r.data, ".svg")
);
document.getElementById("btn-dl-drawio").addEventListener("click", () =>
  downloadArtifact(computeDrawio, `${sampleEl.value}.drawio`, "application/xml;charset=utf-8", (r) => r?.ok && r.data, ".drawio")
);
document.getElementById("btn-dl-tf").addEventListener("click", () =>
  downloadArtifact(computeTerraform, "main.tf", "text/plain;charset=utf-8", (r) => r?.bundle?.files?.["main.tf"], "main.tf")
);
document.querySelectorAll(".tab-btn").forEach((btn) =>
  btn.addEventListener("click", () => selectTab(btn.getAttribute("data-tab") || "svg"))
);
window.addEventListener("pagehide", revokeActiveSvgUrl);
void boot();
