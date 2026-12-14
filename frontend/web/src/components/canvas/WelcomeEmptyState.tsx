import React, { useState } from "react";

import type { DocumentSummary, SampleId } from "../../api/types";
import brandLogoUrl from "../../assets/logo.svg?no-inline";
import { IcoDownload, IcoLayers, IcoPlus, IcoSparkles } from "../SvgIcon";
import { EXAMPLE_ITEMS } from "../toolbar/SampleDropdown";

interface WelcomeEmptyStateProps {
  recentDocuments?: DocumentSummary[];
  onSelectDocument?: (docId: string) => void;
  onLoadSample: (sampleId?: SampleId) => void;
  onImportFile: () => void;
  onDropFile?: (file: File) => void;
  onOpenAiGenerate: () => void;
}

const CARD = "p2a-card p2a-tr p2a-hsh flex flex-col items-center rounded-xl border p-4 text-center";
const IBOX = "mb-2 inline-flex h-10 w-10 items-center justify-center rounded-lg border";

export const WelcomeEmptyState: React.FC<WelcomeEmptyStateProps> = ({
  recentDocuments = [],
  onSelectDocument,
  onLoadSample,
  onImportFile,
  onDropFile,
  onOpenAiGenerate
}) => {
  const [sample, setSample] = useState<Exclude<SampleId, "blank">>("aws_workload_discovery");
  const [drag, setDrag] = useState(false);
  const recent = recentDocuments.slice(0, 4);

  const card = (
    tid: string,
    title: string,
    desc: string,
    hCls: string,
    bg: string,
    Icon: React.FC<{ className?: string; style?: React.CSSProperties }>,
    iStyle: React.CSSProperties | undefined,
    onClick: () => void
  ) => (
    <button key={tid} type="button" data-testid={tid} onClick={onClick} className={`${CARD} ${hCls}`}>
      <span className={`${IBOX} ${bg}`}><Icon className="h-5 w-5" style={iStyle} /></span>
      <span className="text-sm font-semibold">{title}</span>
      <span className="mt-1 p2a-xs p2a-muted">{desc}</span>
    </button>
  );

  return (
    <div
      data-testid="welcome-empty-state"
      onDragOver={(e) => { if (onDropFile && Array.from(e.dataTransfer.types ?? []).includes("Files")) { e.preventDefault(); setDrag(true); } }}
      onDragLeave={() => setDrag(false)}
      onDrop={(e) => { setDrag(false); const f = e.dataTransfer.files?.[0]; if (f && onDropFile) { e.preventDefault(); onDropFile(f); } }}
      className={`flex h-full w-full flex-col items-center justify-center overflow-y-auto p2a-bg-c p-6 p2a-txt ${drag ? "p2a-ring outline-amber-500" : ""}`}
    >
      <div className="w-full max-w-3xl text-center">
        <img src={brandLogoUrl} alt="prompt2aws logo" className="mx-auto mb-4 h-20 w-20" />
        <h2 className="text-lg font-bold tracking-tight">prompt2aws Local Architecture Workbench</h2>
        <p className="mt-2 text-sm p2a-sub">
          Local-first AWS diagramming, Rust auto-layout, Terraform baseline, offline pricing, and bounded simulation — zero credentials required.
        </p>

        <div className="mt-8 grid grid-cols-1 gap-4 sm:grid-cols-4">
          {card("welcome-blank-canvas-btn", "New Blank Canvas", "Empty AWS Cloud diagram saved locally", "p2a-hb-aws", "p2a-btn-accent", IcoPlus, undefined, () => onLoadSample("blank"))}

          <div className={`${CARD} p2a-hb-aws`}>
            <span className={`${IBOX} p2a-btn-accent`}><IcoLayers className="h-5 w-5" /></span>
            <span className="text-sm font-semibold">Load AWS Sample</span>
            <select aria-label="Choose AWS Sample" data-testid="welcome-sample-select" value={sample} onChange={(e) => setSample(e.target.value as Exclude<SampleId, "blank">)} className="p2a-ctl mt-1.5 w-full p2a-xs">
              {EXAMPLE_ITEMS.map((item) => <option key={item.id} value={item.id} className="p2a-option">{item.title}</option>)}
            </select>
            <button type="button" data-testid="welcome-load-sample-btn" onClick={() => onLoadSample(sample)} className="p2a-btn-navy mt-2 w-full justify-center">
              Open Sample
            </button>
          </div>

          {card("welcome-import-btn", "Import .p2a.yaml / .drawio", "Drop or pick .tf, .template, CloudFormation, Draw.io, or .p2a.yaml", "p2a-hb-aws", "p2a-badge-success", IcoDownload, { transform: "rotate(180deg)" }, onImportFile)}
          {card("welcome-ai-btn", "Generate with AI", "Describe AWS workload — preview & approve diff", "p2a-hb-aws", "p2a-ind", IcoSparkles, undefined, onOpenAiGenerate)}
        </div>

        {recent.length > 0 && onSelectDocument ? (
          <div data-testid="welcome-recent-canvases" className="p2a-card mt-5 rounded-xl border p-3 text-left">
            <div className="p2a-sec-hdr mb-2">Recent Canvases</div>
            <div className="grid grid-cols-1 gap-2 sm:grid-cols-2">
              {recent.map((doc) => (
                <button key={doc.id} type="button" data-testid={`recent-canvas-${doc.id}`} onClick={() => onSelectDocument(doc.id)} className="p2a-bg-s p2a-bdr p2a-row rounded-lg border px-3 py-2 p2a-sm p2a-hov">
                  <span className="truncate font-semibold">{doc.title}</span>
                  <span className="shrink-0 font-mono p2a-xs p2a-muted">r{doc.document_revision}</span>
                </button>
              ))}
            </div>
          </div>
        ) : null}
      </div>
    </div>
  );
};
