/**
 * Pure DOM construction helpers for the zero-backend WASM playground.
 * Uses only `document.createElement`, `textContent`, and `replaceChildren`
 * with zero HTML string injection.
 */

export function el(tag, className, text) {
  const node = document.createElement(tag);
  if (className) node.className = className;
  if (text !== undefined && text !== null) node.textContent = String(text);
  return node;
}

export function clearEl(node) {
  node.replaceChildren();
}

export function createPill(text, variant = "neutral") {
  return el("span", `pill pill-${variant}`, text);
}

export function createCodeBlock(text) {
  return el("pre", "code-out", text == null ? "" : String(text));
}

export function createErrorBox(code, message) {
  const box = el("div", "error-box");
  if (code) {
    box.append(el("strong", "", `[${code}] `));
  }
  box.append(document.createTextNode(String(message || "Unknown error")));
  return box;
}

export function createMetricGrid(metrics) {
  const grid = el("div", "metric-grid");
  for (const item of metrics) {
    const card = el("div", "metric-card");
    card.append(el("div", "metric-label", item.label));
    card.append(el("div", "metric-value", item.value));
    grid.append(card);
  }
  return grid;
}

export function createButton(label, className, onClick) {
  const btn = el("button", className, label);
  btn.type = "button";
  btn.addEventListener("click", onClick);
  return btn;
}

export function prettyJson(value) {
  try {
    return JSON.stringify(value, null, 2);
  } catch (err) {
    return `Unable to format JSON: ${String(err)}`;
  }
}

export function downloadText(fileName, content, mimeType) {
  if (!content) return;
  const blob = new Blob([content], { type: mimeType });
  const url = URL.createObjectURL(blob);
  const a = document.createElement("a");
  a.href = url;
  a.download = fileName;
  document.body.appendChild(a);
  a.click();
  a.remove();
  URL.revokeObjectURL(url);
}

export function severityVariant(severity) {
  const s = String(severity || "").toLowerCase();
  if (s === "error" || s === "critical" || s === "high") return "err";
  if (s === "warning" || s === "medium" || s === "low") return "warn";
  if (s === "pass" || s === "ok") return "ok";
  return "neutral";
}

export function syncSampleOptions(sampleEl, samples) {
  const existing = new Set(Array.from(sampleEl.options, (o) => o.value));
  for (const s of samples) {
    if (existing.has(s.id)) continue;
    const opt = document.createElement("option");
    opt.value = s.id;
    opt.textContent = s.label;
    sampleEl.append(opt);
  }
}

export function syncPageOptions(pageEl, state, valResult) {
  pageEl.replaceChildren();
  const pages = Array.isArray(valResult?.pages) ? valResult.pages : null;
  if (!pages) {
    state.knownPages = [];
    pageEl.append(el("option", "", "Invalid YAML (pages unavailable)"));
    pageEl.firstElementChild.value = "";
    pageEl.disabled = true;
    return false;
  }
  state.knownPages = pages;
  if (pages.length === 0) {
    state.activePageId = "";
    state.selectedEdgeId = "";
    pageEl.append(el("option", "", "No pages"));
    pageEl.firstElementChild.value = "";
    pageEl.disabled = true;
    return true;
  }
  for (const p of pages) {
    const label = p.name && p.name !== p.id ? `${p.name} (${p.id})` : p.id;
    const opt = el("option", "", label);
    opt.value = p.id;
    pageEl.append(opt);
  }
  if (!pages.some((p) => p.id === state.activePageId)) {
    state.activePageId = pages[0].id;
    state.selectedEdgeId = "";
  }
  pageEl.value = state.activePageId;
  pageEl.disabled = false;
  return true;
}
