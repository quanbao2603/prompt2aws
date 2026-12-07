import React, { useEffect, useState } from "react";

import { downloadTextFile } from "../../api/artifactDownload";
import type { WorkbenchApiPort } from "../../api/client";
import type { IacTargetFormat, TerraformBundle } from "../../api/types";
import { IcoAlert, IcoCheck, IcoCode, IcoCopy, IcoDownload } from "../SvgIcon";
import { EmptyWorkbenchNotice, errMsg, WorkbenchError } from "./WorkbenchShared";

export interface TerraformViewProps {
  api: WorkbenchApiPort;
  docId: string;
}

const IAC_FORMATS: ReadonlyArray<{ id: IacTargetFormat; label: string; heading: string }> = [
  { id: "terraform", label: "Terraform HCL", heading: "Terraform HCL Baseline (Offline Preview)" },
  { id: "cloudformation", label: "CloudFormation", heading: "CloudFormation YAML (Offline Preview)" },
  { id: "cdk", label: "AWS CDK (TS)", heading: "AWS CDK TypeScript (Offline Preview)" }
];

function pickDefaultFile(names: string[], files: Record<string, string>, prev: string): string {
  if (names.length === 0) return "";
  if (prev && files[prev]) return prev;
  for (const candidate of ["main.tf", "template.yaml", "lib/architecture-stack.ts"]) {
    if (names.includes(candidate)) return candidate;
  }
  return names[0];
}

export const TerraformWorkbenchView: React.FC<TerraformViewProps> = ({ api, docId }) => {
  const [format, setFormat] = useState<IacTargetFormat>("terraform");
  const [bundle, setBundle] = useState<TerraformBundle | null>(null);
  const [activeFile, setActiveFile] = useState("main.tf");
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [copied, setCopied] = useState(false);

  // Fetch once per `(docId, format)` — never re-fetch on file tab switch (`P2-3`).
  useEffect(() => {
    if (!docId) return undefined;
    let active = true;
    setLoading(true);
    setError(null);
    const req =
      format === "terraform" ? api.getTerraformBundle(docId) : api.getIacBundle(docId, format);
    void req
      .then((b) => {
        if (!active) return;
        setBundle(b);
        const names = Object.keys(b.files);
        setActiveFile((prev) => pickDefaultFile(names, b.files, prev));
      })
      .catch((err: unknown) => {
        if (active) setError(errMsg(err));
      })
      .finally(() => {
        if (active) setLoading(false);
      });
    return () => {
      active = false;
    };
  }, [api, docId, format]);

  if (!docId) return <EmptyWorkbenchNotice title="Terraform HCL Baseline" />;
  if (error) return <WorkbenchError message={error} />;
  if (!bundle) {
    return (
      <div className="p-6 text-sm p2a-muted">
        Generating deterministic Terraform HCL...
      </div>
    );
  }

  const fileNames = Object.keys(bundle.files);
  const content = bundle.files[activeFile] ?? "";

  const handleCopy = async () => {
    try {
      await navigator.clipboard.writeText(content);
      setCopied(true);
      setTimeout(() => setCopied(false), 1500);
    } catch {
      // Clipboard unavailable in restricted context.
    }
  };

  const activeMeta = IAC_FORMATS.find((f) => f.id === format) ?? IAC_FORMATS[0];

  return (
    <div className="p2a-panel flex h-full flex-col p-4">
      <div className="mb-3 flex flex-wrap items-center justify-between gap-2">
        <div>
          <h2 className="flex items-center gap-2 text-base font-bold p2a-txt">
            <IcoCode className="h-4 w-4 p2a-aws" />
            {activeMeta.heading}
          </h2>
          <p className="text-xs p2a-muted">
            Mapped: {bundle.mapped_resources.length} · Unmapped: {bundle.unmapped_ids.length} · r{bundle.provenance.document_revision}
          </p>
        </div>
        <div className="flex flex-wrap items-center gap-2">
          <div role="group" aria-label="IaC Target Format" className="inline-flex rounded-lg border p2a-bdr p2a-bg-s p-0.5">
            {IAC_FORMATS.map((opt) => (
              <button
                key={opt.id} type="button" disabled={loading} aria-pressed={format === opt.id}
                data-testid={`iac-format-${opt.id}`} onClick={() => setFormat(opt.id)}
                className={`p2a-tr rounded-md px-2 py-1 p2a-sm font-semibold ${format === opt.id ? "p2a-navy" : "p2a-sub p2a-hov"} disabled:opacity-40`}
              >
                {opt.label}
              </button>
            ))}
          </div>
          <span className="p2a-btn-accent inline-flex items-center gap-1 rounded-full border px-2 py-1 p2a-sm font-semibold">
            <IcoAlert className="h-3.5 w-3.5" />
            requires_approval: true
          </span>
          <button type="button" onClick={() => void handleCopy()} className="p2a-btn-card">
            {copied ? <IcoCheck className="h-3.5 w-3.5 text-emerald-500" /> : <IcoCopy className="h-3.5 w-3.5" />}
            {copied ? "Copied" : "Copy"}
          </button>
          <button type="button" onClick={() => downloadTextFile(activeFile, content, "text/plain;charset=utf-8")} className="p2a-btn-navy">
            <IcoDownload className="h-3.5 w-3.5" /> Download {activeFile}
          </button>
        </div>
      </div>

      <div className="mb-2 flex gap-1 border-b p2a-bdr">
        {fileNames.map((name) => (
          <button
            key={name}
            type="button"
            onClick={() => setActiveFile(name)}
            className={`rounded-t-md px-3 py-1.5 font-mono text-xs font-medium ${
              activeFile === name
                ? "border border-b-0 p2a-bdr bg-slate-900 text-amber-300"
                : "p2a-sub p2a-hov"
            }`}
          >
            {name}
          </button>
        ))}
      </div>

      <pre className="min-h-0 flex-1 overflow-auto rounded-lg p2a-code p-4 font-mono text-xs leading-relaxed text-slate-100">
        {content}
      </pre>
    </div>
  );
};

export default TerraformWorkbenchView;
