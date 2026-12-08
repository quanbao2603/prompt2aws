/**
 * Pure DOM renderers for Executable Cloud Architecture tabs:
 * - Validate IaC/HCL (`wasm_validate_iac` + `wasm_validate_hcl`)
 * - Well-Architected Review (`wasm_review_yaml`)
 * - Drift Compare (`wasm_compare_iac`)
 */

import { DEFAULT_DRIFT_CFN, DEFAULT_DRIFT_HCL, DEFAULT_HCL_SAMPLE, HOSTILE_HCL_SAMPLE } from "./samples.js";
import { createDocumentScopeBanner } from "./renderers.js";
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

function renderHclReportCard(title, res) {
  const card = el("div", "panel-card");
  const head = el("div", "item-head");
  head.append(el("strong", "", title));
  if (!res) {
    head.append(createPill("Not Run", "neutral"));
    card.append(head);
    return card;
  }
  if (res.message && !res.report) {
    card.append(head, createErrorBox(res.code, res.message));
    return card;
  }
  const report = res.report || {};
  head.append(createPill(report.valid ? "VALID" : "FAILED", report.valid ? "ok" : "err"));
  head.append(el("span", "muted", `Blocks: ${report.block_count ?? 0}`));
  head.append(el("span", "muted", `Resources: ${(report.resource_addresses || []).length}`));
  card.append(head);

  const diags = Array.isArray(report.diagnostics) ? report.diagnostics : [];
  const list = el("div", "item-list");
  if (diags.length === 0) {
    list.append(el("div", "issue-ok", "0 static HCL syntax or security issues found."));
  } else {
    for (const d of diags) {
      const row = el("div", "item-row");
      const rowHead = el("div", "item-head");
      rowHead.append(createPill(d.severity || "info", severityVariant(d.severity)));
      rowHead.append(el("strong", "", d.code || "HCL"));
      rowHead.append(el("span", "muted", `${d.file || "main.tf"}:${d.line || 0}`));
      row.append(rowHead, el("div", "", d.message || ""));
      list.append(row);
    }
  }
  card.append(list);
  return card;
}

export function renderIacValidateTab(container, iacRes, hclRes, state, handlers) {
  clearEl(container);
  const stack = el("div", "panel-stack");
  stack.append(createDocumentScopeBanner("IaC/HCL Validation", state.knownPages));

  stack.append(renderHclReportCard("Generated Terraform Static Check (wasm_validate_iac)", iacRes));

  const rawCard = el("div", "panel-card");
  rawCard.append(el("strong", "", "Raw Terraform HCL Static Security Validator (wasm_validate_hcl)"));

  const toolbar = el("div", "panel-toolbar");
  toolbar.style.marginTop = "8px";
  toolbar.append(
    createButton("Validate Raw HCL", "primary", () => handlers.onValidateRawHcl(textarea.value)),
    createButton("Load Generated main.tf", "subtle", () => handlers.onLoadGeneratedIntoHcl()),
    createButton("Load Safe Sample", "subtle", () => handlers.onSetRawHcl(DEFAULT_HCL_SAMPLE)),
    createButton("Load Hostile (local-exec)", "subtle", () => handlers.onSetRawHcl(HOSTILE_HCL_SAMPLE))
  );

  const textarea = el("textarea", "secondary-editor");
  textarea.spellcheck = false;
  textarea.setAttribute("aria-label", "Raw Terraform HCL input");
  textarea.value = state.rawHcl;
  textarea.addEventListener("input", () => handlers.onRawHclDraftChange(textarea.value));

  rawCard.append(toolbar, textarea);
  stack.append(rawCard);

  stack.append(renderHclReportCard("Raw HCL Validation Result", hclRes));
  stack.append(createCodeBlock(prettyJson({ generated_iac: iacRes, raw_hcl: hclRes })));
  container.append(stack);
}

export function renderReviewTab(container, res, state, handlers) {
  clearEl(container);
  const stack = el("div", "panel-stack");
  stack.append(createDocumentScopeBanner("Well-Architected Review", state.knownPages));
  const toolbar = el("div", "panel-toolbar");

  const budgetLabel = el("label", "", "Monthly Budget (USD):");
  const budgetInput = el("input");
  budgetInput.type = "number";
  budgetInput.min = "0";
  budgetInput.step = "50";
  budgetInput.placeholder = "optional (e.g. 300)";
  budgetInput.value = state.reviewBudget;
  budgetLabel.append(budgetInput);

  const strictLabel = el("label", "inline-check");
  const strictBox = el("input");
  strictBox.type = "checkbox";
  strictBox.checked = Boolean(state.strictGuardrails);
  strictLabel.append(strictBox, el("span", "", "Strict Guardrails"));

  toolbar.append(
    budgetLabel,
    strictLabel,
    createButton("Run Well-Architected Review", "primary", () =>
      handlers.onRunReview(budgetInput.value, strictBox.checked)
    )
  );

  for (const mode of ["findings", "markdown", "json"]) {
    const label = mode === "findings" ? "Findings" : mode === "markdown" ? "Markdown" : "JSON";
    const cls = state.reviewViewMode === mode ? "subtle active" : "subtle";
    toolbar.append(createButton(label, cls, () => handlers.onSwitchReviewMode(mode)));
  }
  stack.append(toolbar);

  if (!res || !res.ok) {
    stack.append(createErrorBox(res?.code || "REVIEW_ERROR", res?.message || "Review unavailable."));
    container.append(stack);
    return;
  }

  const review = res.bundle?.review || {};
  const summary = review.summary || {};
  const pricing = res.bundle?.pricing || {};
  const estCost = typeof pricing.total_monthly_usd_est === "number"
    ? `$${pricing.total_monthly_usd_est.toFixed(2)}/mo`
    : "N/A";

  stack.append(
    createMetricGrid([
      { label: "Guardrails", value: review.guardrail_passed ? "PASSED" : "BLOCKED" },
      { label: "Open Findings", value: String(summary.open_count ?? 0) },
      { label: "Blocking", value: String(summary.blocking_guardrails ?? 0) },
      { label: "Est. Monthly Cost", value: estCost }
    ])
  );

  if (state.reviewViewMode === "markdown") {
    stack.append(createCodeBlock(res.bundle?.markdown_report || ""));
  } else if (state.reviewViewMode === "json") {
    stack.append(createCodeBlock(prettyJson(res.bundle)));
  } else {
    const findings = Array.isArray(review.findings) ? review.findings : [];
    const card = el("div", "panel-card");
    const list = el("div", "item-list");
    if (findings.length === 0) {
      list.append(createPill("0 Well-Architected findings", "ok"));
    } else {
      for (const f of findings) {
        const row = el("div", "item-row");
        const head = el("div", "item-head");
        head.append(createPill(f.severity || "info", severityVariant(f.severity)));
        head.append(createPill(f.pillar || "general", "neutral"));
        head.append(el("strong", "", `${f.rule_id || ""} ${f.title || ""}`.trim()));
        row.append(head);
        if (f.rationale) row.append(el("div", "muted", f.rationale));
        list.append(row);
      }
    }
    card.append(list);
    stack.append(card);
  }
  container.append(stack);
}

export function renderDriftTab(container, res, state, handlers) {
  clearEl(container);
  const stack = el("div", "panel-stack");
  stack.append(createDocumentScopeBanner("Drift Comparison", state.knownPages));

  const inputCard = el("div", "panel-card");
  inputCard.append(el("strong", "", "External IaC Source for Offline Drift Comparison (wasm_compare_iac)"));

  const toolbar = el("div", "panel-toolbar");
  toolbar.style.marginTop = "8px";

  const kindLabel = el("label", "", "Source Kind:");
  const kindSelect = el("select");
  for (const optDef of [
    { value: "terraform", label: "Terraform HCL" },
    { value: "terraform_json", label: "Terraform JSON" },
    { value: "cloudformation", label: "CloudFormation / CDK" }
  ]) {
    const opt = el("option", "", optDef.label);
    opt.value = optDef.value;
    if (optDef.value === state.driftSourceKind) opt.selected = true;
    kindSelect.append(opt);
  }
  kindLabel.append(kindSelect);

  const idLabel = el("label", "", "Source ID:");
  const idInput = el("input");
  idInput.type = "text";
  idInput.value = state.driftSourceId;
  idLabel.append(idInput);

  const textarea = el("textarea", "secondary-editor");
  textarea.spellcheck = false;
  textarea.setAttribute("aria-label", "External Terraform HCL or CloudFormation comparison input");
  textarea.value = state.driftContent;
  textarea.addEventListener("input", () => handlers.onDriftDraftChange(textarea.value));
  kindSelect.addEventListener("change", () => handlers.onDriftMetaChange(kindSelect.value, idInput.value));
  idInput.addEventListener("input", () => handlers.onDriftMetaChange(kindSelect.value, idInput.value));

  toolbar.append(
    kindLabel,
    idLabel,
    createButton("Run Drift Compare", "primary", () =>
      handlers.onRunDrift(kindSelect.value, idInput.value, textarea.value)
    ),
    createButton("Load Generated TF", "subtle", () => handlers.onLoadGeneratedIntoDrift()),
    createButton("Sample Drift TF", "subtle", () =>
      handlers.onSetDriftPreset("terraform", "demo-tf", DEFAULT_DRIFT_HCL)
    ),
    createButton("Sample CFN", "subtle", () =>
      handlers.onSetDriftPreset("cloudformation", "demo-cfn", DEFAULT_DRIFT_CFN)
    )
  );
  inputCard.append(toolbar, textarea);
  stack.append(inputCard);

  if (!res) {
    stack.append(el("p", "muted", "Click 'Run Drift Compare' to compare the diagram against external IaC."));
    container.append(stack);
    return;
  }
  if (!res.ok) {
    stack.append(createErrorBox(res.code || "DRIFT_ERROR", res.message || "Drift comparison failed."));
    container.append(stack);
    return;
  }

  const cmp = res.comparison || {};
  const drift = cmp.drift || {};
  const items = Array.isArray(drift.items) ? drift.items : [];
  const s2d = cmp.source_to_diagram_proposal || {};
  const d2i = cmp.diagram_to_iac_proposal || {};

  stack.append(
    createMetricGrid([
      { label: "In Sync", value: String(drift.in_sync_count ?? 0) },
      { label: "Drift Items", value: String(items.length) },
      { label: "Stale Candidates", value: String((drift.stale_candidates || []).length) },
      { label: "Approval Gated", value: drift.requires_approval ? "YES (Preview Only)" : "No Changes" }
    ])
  );

  const propBar = el("div", "panel-toolbar");
  propBar.append(
    createPill(
      `IaC -> Diagram Proposal: ${s2d.requires_approval ? "requires approval" : "clean"}`,
      s2d.requires_approval ? "warn" : "ok"
    ),
    createPill(
      `Diagram -> IaC Ops: ${(d2i.operations || []).length}`,
      (d2i.operations || []).length > 0 ? "warn" : "ok"
    )
  );
  stack.append(propBar);

  if (items.length > 0) {
    const card = el("div", "panel-card");
    const list = el("div", "item-list");
    for (const item of items) {
      const row = el("div", "item-row");
      const head = el("div", "item-head");
      head.append(createPill(item.kind || "drift", severityVariant(item.severity)));
      head.append(el("strong", "", `${item.resource_type || ""} (${item.element_id || ""})`));
      row.append(head);
      if (item.recommended_action) row.append(el("div", "muted", item.recommended_action));
      list.append(row);
    }
    card.append(list);
    stack.append(card);
  }
  stack.append(createCodeBlock(prettyJson(cmp)));
  container.append(stack);
}
