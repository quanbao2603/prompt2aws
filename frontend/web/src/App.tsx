import React, { useEffect, useMemo, useState } from "react";
import {
  AiProposalDto,
  buildPinNodeLayoutPatch,
  DocumentSummary,
  LayoutResult,
  LocalCanvasApiClient,
  NetworkState,
  VersionSummary
} from "./api";

export function App(): React.ReactElement {
  const api = useMemo(() => new LocalCanvasApiClient(), []);
  const [networkState, setNetworkState] = useState<NetworkState>("local-only");
  const [docs, setDocs] = useState<DocumentSummary[]>([]);
  const [activeDocId, setActiveDocId] = useState<string>("");
  const [revision, setRevision] = useState<number>(0);
  const [layout, setLayout] = useState<LayoutResult | null>(null);
  const [versions, setVersions] = useState<VersionSummary[]>([]);
  const [selectedNodeId, setSelectedNodeId] = useState<string | null>(null);
  const [prompt, setPrompt] = useState<string>("");
  const [proposal, setProposal] = useState<AiProposalDto | null>(null);
  const [statusMessage, setStatusMessage] = useState<string>("Ready (local-only)");
  const [exportPreview, setExportPreview] = useState<string>("");

  useEffect(() => {
    void (async () => {
      try {
        const h = await api.getHealth();
        setNetworkState(h.network_state);
        const list = await api.listDocuments();
        setDocs(list);
        if (list.length > 0) {
          setActiveDocId(list[0].id);
        }
      } catch (err) {
        setStatusMessage(err instanceof Error ? err.message : String(err));
      }
    })();
  }, [api]);

  useEffect(() => {
    if (!activeDocId) return;
    void refreshActiveDoc(activeDocId);
  }, [activeDocId]);

  async function refreshActiveDoc(docId: string): Promise<void> {
    try {
      const [res, vers] = await Promise.all([api.getLayout(docId), api.listVersions(docId)]);
      setRevision(res.document_revision);
      setLayout(res.layouts[0] ?? null);
      setVersions(vers);
    } catch (err) {
      setStatusMessage(err instanceof Error ? err.message : String(err));
    }
  }

  async function handleNudgeSelectedNode(dx: number, dy: number): Promise<void> {
    if (!activeDocId || !layout || !selectedNodeId) return;
    const nodeGeom = layout.nodes[selectedNodeId];
    if (!nodeGeom) return;
    const prevLayout = layout;
    const nextX = nodeGeom.body_rect.x + dx;
    const nextY = nodeGeom.body_rect.y + dy;
    try {
      const payload = buildPinNodeLayoutPatch(
        layout.page_id,
        revision,
        layout.full_fingerprint,
        selectedNodeId,
        nextX,
        nextY,
        `canvas-${Date.now()}`
      );
      const updated = await api.applyLayoutPatch(activeDocId, payload);
      setRevision(updated.summary.document_revision);
      setLayout(updated.layouts[0] ?? prevLayout);
      setStatusMessage(`Pinned '${selectedNodeId}' (topology fingerprint unchanged)`);
    } catch (err) {
      // Optimistic rollback on conflict
      setLayout(prevLayout);
      setStatusMessage(`Rolled back: ${err instanceof Error ? err.message : String(err)}`);
    }
  }

  async function handleAiPropose(): Promise<void> {
    if (!activeDocId || !prompt.trim()) return;
    try {
      const prop = await api.proposeAiEdit(activeDocId, prompt, "mock");
      setProposal(prop);
      setStatusMessage(`Preview ready (${prop.proposal_id}) — awaiting human approval`);
    } catch (err) {
      setStatusMessage(err instanceof Error ? err.message : String(err));
    }
  }

  async function handleAiApprove(): Promise<void> {
    if (!activeDocId || !proposal) return;
    try {
      await api.commitAiProposal(activeDocId, proposal);
      setProposal(null);
      setPrompt("");
      await refreshActiveDoc(activeDocId);
      setStatusMessage("Approved AI proposal committed cleanly");
    } catch (err) {
      setStatusMessage(err instanceof Error ? err.message : String(err));
    }
  }

  async function handleExport(format: "svg" | "drawio" | "mermaid"): Promise<void> {
    if (!activeDocId) return;
    try {
      const out = await api.exportArtifact(activeDocId, format);
      setExportPreview(out.content.data.slice(0, 800));
      setStatusMessage(`Exported ${format.toUpperCase()} (${out.content.data.length} chars)`);
    } catch (err) {
      setStatusMessage(err instanceof Error ? err.message : String(err));
    }
  }

  const viewBox = layout
    ? `${layout.bounds.x - 24} ${layout.bounds.y - 24} ${layout.bounds.w + 48} ${layout.bounds.h + 48}`
    : "0 0 800 500";

  return (
    <div style={{ fontFamily: "system-ui, sans-serif", display: "grid", gridTemplateColumns: "260px 1fr 300px", height: "100vh" }}>
      <aside style={{ borderRight: "1px solid #d0d7de", padding: 12, overflowY: "auto" }}>
        <h3 style={{ marginTop: 0 }}>prompt2aws Canvas</h3>
        <div data-testid="network-badge" style={{ fontSize: 12, padding: "4px 8px", background: "#eef6ff", borderRadius: 4, marginBottom: 12 }}>
          Network: <strong>{networkState}</strong> | Rev: <strong>{revision}</strong>
        </div>

        <label htmlFor="doc-select" style={{ fontSize: 12, fontWeight: 600 }}>Documents</label>
        <select
          id="doc-select"
          value={activeDocId}
          onChange={(e) => setActiveDocId(e.target.value)}
          style={{ width: "100%", margin: "6px 0 14px" }}
        >
          {docs.map((d) => (
            <option key={d.id} value={d.id}>{d.title} (r{d.document_revision})</option>
          ))}
        </select>

        <h4>Export</h4>
        <div style={{ display: "flex", gap: 6, flexWrap: "wrap", marginBottom: 14 }}>
          <button onClick={() => void handleExport("svg")}>SVG</button>
          <button onClick={() => void handleExport("drawio")}>Draw.io</button>
          <button onClick={() => void handleExport("mermaid")}>Mermaid</button>
        </div>

        <h4>Version History ({versions.length})</h4>
        <ul style={{ listStyle: "none", padding: 0, fontSize: 12 }}>
          {versions.map((v) => (
            <li key={v.version_id} style={{ borderBottom: "1px solid #eee", padding: "6px 0" }}>
              <div><strong>r{v.document_revision}</strong> — {v.summary}</div>
              <div style={{ color: "#666" }}>{v.actor}</div>
              <button
                style={{ marginTop: 4 }}
                onClick={() => void api.restoreVersion(activeDocId, v.version_id, revision).then(() => refreshActiveDoc(activeDocId))}
              >
                Restore
              </button>
            </li>
          ))}
        </ul>
      </aside>

      <main style={{ display: "flex", flexDirection: "column", background: "#fafbfc" }}>
        <div style={{ padding: "8px 12px", borderBottom: "1px solid #d0d7de", display: "flex", justifyContent: "space-between", fontSize: 13 }}>
          <span>{statusMessage}</span>
          {selectedNodeId && (
            <span style={{ display: "flex", gap: 6 }}>
              Selected: <strong>{selectedNodeId}</strong>
              <button onClick={() => void handleNudgeSelectedNode(16, 0)}>Pin +16px X</button>
              <button onClick={() => void handleNudgeSelectedNode(0, 16)}>Pin +16px Y</button>
            </span>
          )}
        </div>
        <svg viewBox={viewBox} style={{ flex: 1, width: "100%", height: "100%" }}>
          {layout &&
            Object.entries(layout.containers).map(([id, c]) => (
              <g key={id} data-p2a-id={id}>
                <rect
                  x={c.outer_rect.x}
                  y={c.outer_rect.y}
                  width={c.outer_rect.w}
                  height={c.outer_rect.h}
                  fill="#ffffff"
                  stroke="#545b64"
                  strokeDasharray="6 4"
                  rx={4}
                />
                <text x={c.header_rect.x + 8} y={c.header_rect.y + 18} fontSize={12} fontWeight={600}>
                  {id}
                </text>
              </g>
            ))}
          {layout &&
            Object.entries(layout.edges).map(([id, e]) => (
              <polyline
                key={id}
                data-p2a-id={id}
                fill="none"
                stroke="#374151"
                strokeWidth={1.6}
                points={e.points.map((p) => `${p.x},${p.y}`).join(" ")}
              />
            ))}
          {layout &&
            Object.entries(layout.nodes).map(([id, n]) => (
              <g
                key={id}
                data-p2a-id={id}
                style={{ cursor: "pointer" }}
                onClick={() => setSelectedNodeId(id)}
              >
                <rect
                  x={n.body_rect.x}
                  y={n.body_rect.y}
                  width={n.body_rect.w}
                  height={n.body_rect.h}
                  fill={selectedNodeId === id ? "#dbeafe" : "#ffffff"}
                  stroke={selectedNodeId === id ? "#1d4ed8" : "#232f3e"}
                  strokeWidth={selectedNodeId === id ? 2 : 1.2}
                  rx={6}
                />
                <text
                  x={n.body_rect.x + n.body_rect.w / 2}
                  y={n.label_rect.y + 14}
                  textAnchor="middle"
                  fontSize={11}
                >
                  {n.label_lines.join(" ")}
                </text>
              </g>
            ))}
        </svg>
      </main>

      <aside style={{ borderLeft: "1px solid #d0d7de", padding: 12, overflowY: "auto" }}>
        <h4 style={{ marginTop: 0 }}>AI Semantic Assistant</h4>
        <textarea
          rows={3}
          value={prompt}
          onChange={(e) => setPrompt(e.target.value)}
          placeholder="Describe a semantic architecture change..."
          style={{ width: "100%", boxSizing: "border-box" }}
        />
        <button style={{ marginTop: 6, width: "100%" }} onClick={() => void handleAiPropose()}>
          Preview AI Patch
        </button>

        {proposal && (
          <div style={{ marginTop: 12, padding: 10, border: "1px solid #f59e0b", borderRadius: 6, background: "#fffbeb", fontSize: 12 }}>
            <div><strong>Proposal:</strong> {proposal.proposal_id}</div>
            <div><strong>Status:</strong> {proposal.status}</div>
            {proposal.diff && (
              <ul>
                {proposal.diff.bullet_lines.map((line, i) => (
                  <li key={i}>{line}</li>
                ))}
              </ul>
            )}
            <div style={{ display: "flex", gap: 6 }}>
              <button onClick={() => void handleAiApprove()}>Approve & Commit</button>
              <button onClick={() => setProposal(null)}>Discard</button>
            </div>
          </div>
        )}

        {exportPreview && (
          <div style={{ marginTop: 14 }}>
            <h4>Export Preview</h4>
            <pre style={{ fontSize: 10, background: "#f3f4f6", padding: 8, overflowX: "auto" }}>
              {exportPreview}
            </pre>
          </div>
        )}
      </aside>
    </div>
  );
}
