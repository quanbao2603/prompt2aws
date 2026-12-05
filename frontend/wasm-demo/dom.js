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
