/**
 * Zero-backend interactive browser driver for `crates/p2a-wasm`.
 * Runs 100% client-side with zero network calls and zero browser storage usage.
 */

let wasm = null;
let activeTab = "svg";
let zoom = 1.0;
let lastOutputs = {
  svg: "",
  drawio: "",
  mermaid: "",
  terraformMain: "",
  terraformBundle: null,
  pricing: null,
  simulation: null
};

const yamlEl = document.getElementById("yaml-input");
const sampleEl = document.getElementById("sample-select");
const strictEl = document.getElementById("strict-aws");
const issuesEl = document.getElementById("issues-box");
const viewportEl = document.getElementById("viewport");
const statusLeftEl = document.getElementById("status-left");
const statusRightEl = document.getElementById("status-right");

function downloadText(fileName, content, mimeType) {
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

function escapeHtml(text) {
  return String(text)
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;");
}

function renderActiveTab() {
  if (activeTab === "svg") {
    if (!lastOutputs.svg) {
      viewportEl.innerHTML = "<p>No SVG rendered (fix validation errors first).</p>";
      return;
    }
    viewportEl.innerHTML = `<div id="svg-stage" style="transform: scale(${zoom});">${lastOutputs.svg}</div>`;
    return;
  }
  if (activeTab === "drawio") {
    viewportEl.innerHTML = `<pre class="code-out">${escapeHtml(lastOutputs.drawio)}</pre>`;
    return;
  }
  if (activeTab === "mermaid") {
    viewportEl.innerHTML = `<pre class="code-out">${escapeHtml(lastOutputs.mermaid)}</pre>`;
    return;
  }
  if (activeTab === "terraform") {
    viewportEl.innerHTML = `<pre class="code-out">${escapeHtml(
      lastOutputs.terraformMain || JSON.stringify(lastOutputs.terraformBundle, null, 2)
    )}</pre>`;
    return;
  }
  if (activeTab === "pricing") {
    viewportEl.innerHTML = `<pre class="code-out">${escapeHtml(
      JSON.stringify(lastOutputs.pricing, null, 2)
    )}</pre>`;
    return;
  }
  if (activeTab === "simulation") {
    viewportEl.innerHTML = `<pre class="code-out">${escapeHtml(
      JSON.stringify(lastOutputs.simulation, null, 2)
    )}</pre>`;
  }
}

function runPipeline() {
  if (!wasm) return;
  const yaml = yamlEl.value;
  const strictAws = Boolean(strictEl.checked);
  const t0 = performance.now();

  const val = JSON.parse(wasm.wasm_validate_yaml(yaml, strictAws));
  const issues = val.issues || [];
  if (!val.ok && val.message) {
    issuesEl.innerHTML = `<div class="issue-err"><strong>${escapeHtml(val.code)}</strong>: ${escapeHtml(val.message)}</div>`;
  } else if (issues.length === 0) {
    issuesEl.innerHTML = `<div style="color:#047857;font-weight:600;">Validation PASS: 0 errors, 0 warnings.</div>`;
  } else {
    issuesEl.innerHTML = issues
      .map(
        (i) =>
          `<div class="${i.severity === "error" ? "issue-err" : "issue-warn"}"><strong>[${escapeHtml(i.code)}]</strong> ${escapeHtml(i.message)}</div>`
      )
      .join("");
  }

  const svgRes = JSON.parse(wasm.wasm_export_yaml(yaml, "svg", undefined));
  const drawioRes = JSON.parse(wasm.wasm_export_yaml(yaml, "drawio", undefined));
  const mermaidRes = JSON.parse(wasm.wasm_export_yaml(yaml, "mermaid", undefined));
  const tfRes = JSON.parse(wasm.wasm_generate_terraform(yaml));
  const priceRes = JSON.parse(wasm.wasm_estimate_cost(yaml, "us-east-1"));
  const simRes = JSON.parse(wasm.wasm_simulate_yaml(yaml, 42n, 50000n));

  lastOutputs = {
    svg: svgRes.ok ? svgRes.data : "",
    drawio: drawioRes.ok ? drawioRes.data : drawioRes.message || "",
    mermaid: mermaidRes.ok ? mermaidRes.data : mermaidRes.message || "",
    terraformBundle: tfRes.ok ? tfRes.bundle : tfRes,
    terraformMain: tfRes.ok && tfRes.bundle?.files?.["main.tf"] ? tfRes.bundle.files["main.tf"] : "",
    pricing: priceRes.ok ? priceRes.report : priceRes,
    simulation: simRes.ok ? simRes.run : simRes
  };

  const elapsed = (performance.now() - t0).toFixed(1);
  statusLeftEl.textContent = `Engine: p2a-wasm/1 · Computed Validate + Layout + SVG + Draw.io + Mermaid + Terraform + Pricing + Sim in ${elapsed} ms`;
  renderActiveTab();
}

async function boot() {
  try {
    const mod = await import("./pkg/p2a_wasm.js");
    await mod.default();
    wasm = mod;
    yamlEl.value = wasm.wasm_sample_yaml(sampleEl.value);
    runPipeline();
  } catch (err) {
    issuesEl.innerHTML = `<div class="issue-err">WASM bundle not built yet. Run <code>./scripts/build-wasm-demo.ps1</code> then serve <code>frontend/wasm-demo</code> via HTTP. (${escapeHtml(err)})</div>`;
  }
}

sampleEl.addEventListener("change", () => {
  if (!wasm) return;
  yamlEl.value = wasm.wasm_sample_yaml(sampleEl.value);
  runPipeline();
});

document.getElementById("btn-run").addEventListener("click", runPipeline);
document.getElementById("btn-zoom-in").addEventListener("click", () => {
  zoom = Math.min(2.5, +(zoom + 0.15).toFixed(2));
  statusRightEl.textContent = `Zoom: ${Math.round(zoom * 100)}%`;
  renderActiveTab();
});
document.getElementById("btn-zoom-out").addEventListener("click", () => {
  zoom = Math.max(0.25, +(zoom - 0.15).toFixed(2));
  statusRightEl.textContent = `Zoom: ${Math.round(zoom * 100)}%`;
  renderActiveTab();
});
document.getElementById("btn-dl-svg").addEventListener("click", () =>
  downloadText(`${sampleEl.value}.svg`, lastOutputs.svg, "image/svg+xml")
);
document.getElementById("btn-dl-drawio").addEventListener("click", () =>
  downloadText(`${sampleEl.value}.drawio`, lastOutputs.drawio, "application/xml")
);
document.getElementById("btn-dl-tf").addEventListener("click", () =>
  downloadText("main.tf", lastOutputs.terraformMain, "text/plain")
);

document.querySelectorAll(".tab-btn").forEach((btn) => {
  btn.addEventListener("click", () => {
    document.querySelectorAll(".tab-btn").forEach((b) => b.classList.remove("active"));
    btn.classList.add("active");
    activeTab = btn.getAttribute("data-tab") || "svg";
    renderActiveTab();
  });
});

void boot();
