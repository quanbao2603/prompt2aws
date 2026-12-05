import React, { useEffect, useState } from "react";
import { Check, Code2, Copy, Download, ShieldAlert } from "lucide-react";

import { downloadTextFile } from "../../api/artifactDownload";
import type { WorkbenchApiPort } from "../../api/client";
import type { IacTargetFormat, TerraformBundle } from "../../api/types";
import { EmptyWorkbenchNotice, WorkbenchError } from "./WorkbenchShared";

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
        if (active) setError(err instanceof Error ? err.message : String(err));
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
      <div className="p-6 text-sm text-[var(--p2a-text-muted)]">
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
          <h2 className="flex items-center gap-2 text-base font-bold text-[var(--p2a-text)]">
            <Code2 className="h-4 w-4 text-[#FF9900]" />
            {activeMeta.heading}
          </h2>
          <p className="text-xs text-[var(--p2a-text-muted)]">
            Mapped: {bundle.mapped_resources.length} resource(s) · Unmapped:{" "}
            {bundle.unmapped_ids.length} · Revision r{bundle.provenance.document_revision}
          </p>
        </div>
        <div className="flex flex-wrap items-center gap-2">
          <div
            role="group"
            aria-label="IaC Target Format"
            className="inline-flex rounded-lg border border-[var(--p2a-border)] bg-[var(--p2a-surface-subtle)] p-0.5"
          >
            {IAC_FORMATS.map((opt) => (
              <button
                key={opt.id}
                type="button"
                disabled={loading}
                aria-pressed={format === opt.id}
                data-testid={`iac-format-${opt.id}`}
                onClick={() => setFormat(opt.id)}
                className={`rounded-md px-2.5 py-1 text-[11px] font-semibold transition ${
                  format === opt.id
                    ? "bg-[#232F3E] text-white shadow-2xs"
                    : "text-[var(--p2a-text-secondary)] hover:bg-[var(--p2a-surface-hover)]"
                } disabled:opacity-60`}
              >
                {opt.label}
              </button>
            ))}
          </div>
          <span className="p2a-btn-accent inline-flex items-center gap-1 rounded-full border px-2.5 py-1 text-[11px] font-semibold">
            <ShieldAlert className="h-3.5 w-3.5" />
            requires_approval: true (No auto-apply)
          </span>
          <button
            type="button"
            onClick={() => void handleCopy()}
            className="p2a-card inline-flex items-center gap-1 rounded border px-2.5 py-1 text-xs font-medium hover:bg-[var(--p2a-surface-hover)]"
          >
            {copied ? (
              <Check className="h-3.5 w-3.5 text-emerald-500" />
            ) : (
              <Copy className="h-3.5 w-3.5" />
            )}
            {copied ? "Copied" : "Copy"}
          </button>
          <button
            type="button"
            onClick={() => downloadTextFile(activeFile, content, "text/plain;charset=utf-8")}
            className="inline-flex items-center gap-1 rounded bg-[#232F3E] px-2.5 py-1 text-xs font-semibold text-white hover:bg-slate-700"
          >
            <Download className="h-3.5 w-3.5" /> Download {activeFile}
          </button>
        </div>
      </div>

      <div className="mb-2 flex gap-1 border-b border-[var(--p2a-border)]">
        {fileNames.map((name) => (
          <button
            key={name}
            type="button"
            onClick={() => setActiveFile(name)}
            className={`rounded-t-md px-3 py-1.5 font-mono text-xs font-medium ${
              activeFile === name
                ? "border border-b-0 border-[var(--p2a-border)] bg-slate-900 text-amber-300"
                : "text-[var(--p2a-text-secondary)] hover:bg-[var(--p2a-surface-hover)]"
            }`}
          >
            {name}
          </button>
        ))}
      </div>

      <pre className="min-h-0 flex-1 overflow-auto rounded-lg bg-[var(--p2a-code-bg)] p-4 font-mono text-xs leading-relaxed text-slate-100">
        {content}
      </pre>
    </div>
  );
};

export default TerraformWorkbenchView;
