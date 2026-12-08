/**
 * Keyboard & touch accessible Edge & Label Inspector for `wasm-demo`.
 * Reads `from -> to`, Rust `label_lines`, full canonical `label`, and `edge.description`
 * strictly from Rust `layout_yaml_json` output using safe `textContent` DOM nodes.
 */

import { createPill, el } from "./dom.js";

function renderEdgeDetail(detailEl, edge, semantic) {
  detailEl.replaceChildren();
  if (!edge) {
    detailEl.append(el("div", "muted", "Select an edge above to inspect its full label and description."));
    return;
  }

  const head = el("div", "item-head");
  head.append(el("strong", "", `${edge.from || "?"} -> ${edge.to || "?"}`));
  head.append(createPill(edge.id || "edge", "neutral"));
  if (edge.label_truncated) {
    head.append(createPill("Display Ellipsized (…)", "warn"));
  }
  detailEl.append(head);

  const labelLines = Array.isArray(edge.label_lines) ? edge.label_lines : [];
  const fullLabel =
    typeof semantic?.label === "string" && semantic.label.length > 0
      ? semantic.label
      : labelLines.join(" ");
  const description =
    typeof semantic?.description === "string" && semantic.description.trim().length > 0
      ? semantic.description
      : "";

  const fields = el("dl", "inspector-fields");

  const addField = (term, val, isMuted = false) => {
    const dt = el("dt", "", term);
    const dd = el("dd", isMuted ? "muted" : "", val);
    fields.append(dt, dd);
  };

  addField("Full Label", fullLabel || "(unlabeled)", !fullLabel);
  addField(
    "Rust Rendered Lines",
    labelLines.length > 0 ? labelLines.join(" / ") : "(none)",
    labelLines.length === 0
  );
  addField(
    "Description",
    description || "(No edge description)",
    !description
  );
  detailEl.append(fields);
}

export function renderEdgeInspector(layoutRes, state, onSelectEdge) {
  const section = el("section", "panel-card edge-inspector");
  section.id = "edge-inspector";
  section.setAttribute("aria-label", "Edge and Label Inspector");

  const header = el("div", "item-head");
  header.append(el("strong", "", "Edge & Label Inspector (Keyboard / Touch Accessible)"));

  if (!layoutRes || !layoutRes.ok) {
    section.append(header, el("div", "muted", "Edge details unavailable until layout succeeds."));
    return section;
  }

  const layouts = Array.isArray(layoutRes.layouts) ? layoutRes.layouts : [];
  const activeLayout =
    layouts.find((p) => p.page_id === state.activePageId) || layouts[0] || null;
  const pageId = activeLayout?.page_id || state.activePageId || "";
  const edgesMap = activeLayout?.edges && typeof activeLayout.edges === "object" ? activeLayout.edges : {};
  const edgeIds = Object.keys(edgesMap);
  const pageSemantics =
    (pageId && layoutRes.edge_semantics && layoutRes.edge_semantics[pageId]) || {};

  header.append(createPill(`${edgeIds.length} edge(s)`, "neutral"));
  if (pageId) header.append(el("span", "muted", `page: ${pageId}`));
  section.append(header);

  if (edgeIds.length === 0) {
    section.append(el("div", "muted", "No edges on active page."));
    return section;
  }

  if (!state.selectedEdgeId || !edgesMap[state.selectedEdgeId]) {
    state.selectedEdgeId = edgeIds[0];
  }

  const chipList = el("div", "edge-chip-list");
  chipList.setAttribute("role", "group");
  chipList.setAttribute("aria-label", "Edges on active page");

  const detailEl = el("div", "edge-detail-card");
  detailEl.id = "edge-inspector-detail";
  detailEl.setAttribute("role", "region");
  detailEl.setAttribute("aria-label", "Selected edge details");
  detailEl.setAttribute("aria-live", "polite");

  const buttons = [];
  const selectById = (edgeId) => {
    state.selectedEdgeId = edgeId;
    for (const btn of buttons) {
      const active = btn.dataset.edgeId === edgeId;
      btn.classList.toggle("active", active);
      btn.setAttribute("aria-pressed", active ? "true" : "false");
    }
    renderEdgeDetail(detailEl, edgesMap[edgeId], pageSemantics[edgeId]);
    if (typeof onSelectEdge === "function") onSelectEdge(edgeId);
  };

  edgeIds.forEach((eid, idx) => {
    const edge = edgesMap[eid];
    const sem = pageSemantics[eid] || {};
    const lines = Array.isArray(edge.label_lines) ? edge.label_lines : [];
    const chipLabel = sem.label || lines.join(" ") || `${edge.from} -> ${edge.to}`;
    const btn = el("button", "subtle edge-chip-btn", `${eid}: ${chipLabel}`);
    btn.type = "button";
    btn.dataset.edgeId = eid;
    const isSelected = eid === state.selectedEdgeId;
    btn.classList.toggle("active", isSelected);
    btn.setAttribute("aria-pressed", isSelected ? "true" : "false");
    btn.addEventListener("click", () => selectById(eid));
    btn.addEventListener("keydown", (ev) => {
      if (ev.key === "ArrowRight" || ev.key === "ArrowDown") {
        ev.preventDefault();
        const nextBtn = buttons[(idx + 1) % buttons.length];
        nextBtn.focus();
        selectById(nextBtn.dataset.edgeId);
      } else if (ev.key === "ArrowLeft" || ev.key === "ArrowUp") {
        ev.preventDefault();
        const prevBtn = buttons[(idx - 1 + buttons.length) % buttons.length];
        prevBtn.focus();
        selectById(prevBtn.dataset.edgeId);
      }
    });
    buttons.push(btn);
    chipList.append(btn);
  });

  renderEdgeDetail(detailEl, edgesMap[state.selectedEdgeId], pageSemantics[state.selectedEdgeId]);
  section.append(chipList, detailEl);
  return section;
}
