import React, { useCallback, useEffect, useMemo, useState } from "react";

import { downloadTextFile } from "../../api/artifactDownload";
import type { GeneratedArchitectureSpec } from "../../api/types";
import type { DocumentApiPort } from "../../api/client";
import { IcoAlert, IcoDownload, IcoRefresh, IcoSparkles, IcoX } from "../SvgIcon";

interface ArchitectureSpecModalProps {
  open: boolean;
  api: Pick<DocumentApiPort, "generateArchitectureSpec">;
  docId: string;
  docTitle: string;
  pageId?: string;
  onClose: () => void;
}

type SpecView = "preview" | "raw";

const renderInlineMarkdown = (text: string): React.ReactNode[] => {
  const parts = text.split(/(`[^`]+`|\*\*[^*]+\*\*)/g);
  return parts.map((part, i) => {
    if (part.startsWith("`") && part.endsWith("`") && part.length > 2) {
      return (
        <code key={i} className="p2a-bg-ch p2a-aws rounded px-1 py-0.5 font-mono text-[12px]">
          {part.slice(1, -1)}
        </code>
      );
    }
    if (part.startsWith("**") && part.endsWith("**") && part.length > 4) {
      const inner = part.slice(2, -2);
      const innerParts = inner.split(/(`[^`]+`)/g);
      return (
        <strong key={i} className="p2a-txt font-semibold">
          {innerParts.map((sub, si) =>
            sub.startsWith("`") && sub.endsWith("`") && sub.length > 2 ? (
              <code key={si} className="p2a-bg-ch p2a-aws rounded px-1 py-0.5 font-mono text-[12px]">
                {sub.slice(1, -1)}
              </code>
            ) : (
              <React.Fragment key={si}>{sub}</React.Fragment>
            )
          )}
        </strong>
      );
    }
    return <React.Fragment key={i}>{part}</React.Fragment>;
  });
};

const splitTableRow = (line: string): string[] =>
  line
    .trim()
    .replace(/^\|/, "")
    .replace(/\|$/, "")
    .split("|")
    .map((cell) => cell.trim());

const isSeparatorRow = (line: string): boolean => /^\s*\|?(?:\s*:?-{2,}:?\s*\|)+\s*:?-{2,}:?\s*\|?\s*$/.test(line);

const SafeMarkdownView: React.FC<{ markdown: string }> = ({ markdown }) => {
  const blocks = useMemo(() => {
    const lines = markdown.replace(/\r\n/g, "\n").split("\n");
    const nodes: React.ReactNode[] = [];
    let i = 0;
    let key = 0;

    while (i < lines.length) {
      const line = lines[i];

      if (line.trim().startsWith("```")) {
        const codeLines: string[] = [];
        i += 1;
        while (i < lines.length && !lines[i].trim().startsWith("```")) {
          codeLines.push(lines[i]);
          i += 1;
        }
        if (i < lines.length) i += 1;
        nodes.push(
          <pre key={key++} className="p2a-bg-s p2a-bdr p2a-txt my-2.5 overflow-x-auto rounded-lg border p-3 font-mono text-[12px] leading-relaxed">
            {codeLines.join("\n")}
          </pre>
        );
        continue;
      }

      if (line.trim().startsWith("|") && i + 1 < lines.length && isSeparatorRow(lines[i + 1])) {
        const headers = splitTableRow(line);
        i += 2;
        const rows: string[][] = [];
        while (i < lines.length && lines[i].trim().startsWith("|")) {
          rows.push(splitTableRow(lines[i]));
          i += 1;
        }
        nodes.push(
          <div key={key++} className="p2a-bdr my-3 overflow-x-auto rounded-lg border">
            <table className="w-full border-collapse text-left text-[12px]">
              <thead className="p2a-bg-ch p2a-sub text-[11px] tracking-wide uppercase">
                <tr>
                  {headers.map((h, ci) => (
                    <th key={ci} className="p2a-bdr border-b px-2.5 py-1.5 font-semibold">
                      {renderInlineMarkdown(h)}
                    </th>
                  ))}
                </tr>
              </thead>
              <tbody className="p2a-bdr divide-y">
                {rows.map((row, ri) => (
                  <tr key={ri} className="p2a-hov">
                    {row.map((cell, ci) => (
                      <td key={ci} className="p2a-sub px-2.5 py-1.5 align-top">
                        {renderInlineMarkdown(cell)}
                      </td>
                    ))}
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        );
        continue;
      }

      const heading = /^(#{1,4})\s+(.*)$/.exec(line);
      if (heading) {
        const level = heading[1].length;
        const text = renderInlineMarkdown(heading[2].trim());
        if (level === 1) {
          nodes.push(<h1 key={key++} className="p2a-txt p2a-bdr mt-1 mb-2.5 border-b pb-1.5 text-lg font-bold">{text}</h1>);
        } else if (level === 2) {
          nodes.push(<h2 key={key++} className="p2a-aws mt-4 mb-2 text-[15px] font-bold">{text}</h2>);
        } else {
          nodes.push(<h3 key={key++} className="p2a-txt mt-3 mb-1.5 text-[13px] font-semibold">{text}</h3>);
        }
        i += 1;
        continue;
      }

      if (/^\s*(?:---|\*\*\*)\s*$/.test(line)) {
        nodes.push(<hr key={key++} className="p2a-bdr my-3" />);
        i += 1;
        continue;
      }

      if (/^\s*[-*]\s+/.test(line)) {
        const items: string[] = [];
        while (i < lines.length && /^\s*[-*]\s+/.test(lines[i])) {
          items.push(lines[i].replace(/^\s*[-*]\s+/, ""));
          i += 1;
        }
        nodes.push(
          <ul key={key++} className="p2a-sub my-2 space-y-1 pl-4 text-[13px]">
            {items.map((item, idx) => {
              const check = /^\[([ xX])\]\s+(.*)$/.exec(item);
              if (check) {
                return (
                  <li key={idx} className="flex items-start gap-2">
                    <span className="p2a-tok p2a-bdr-st mt-0.5 inline-flex h-3.5 w-3.5 shrink-0 items-center justify-center rounded border text-[10px]">
                      {check[1].toLowerCase() === "x" ? "✓" : ""}
                    </span>
                    <span>{renderInlineMarkdown(check[2])}</span>
                  </li>
                );
              }
              return (
                <li key={idx} className="list-disc">
                  {renderInlineMarkdown(item)}
                </li>
              );
            })}
          </ul>
        );
        continue;
      }

      if (/^\s*\d+\.\s+/.test(line)) {
        const items: string[] = [];
        while (i < lines.length && /^\s*\d+\.\s+/.test(lines[i])) {
          items.push(lines[i].replace(/^\s*\d+\.\s+/, ""));
          i += 1;
        }
        nodes.push(
          <ol key={key++} className="p2a-sub my-2 list-decimal space-y-1 pl-5 text-[13px]">
            {items.map((item, idx) => (
              <li key={idx}>{renderInlineMarkdown(item)}</li>
            ))}
          </ol>
        );
        continue;
      }

      if (line.trim().length === 0) {
        i += 1;
        continue;
      }

      const para: string[] = [line];
      i += 1;
      while (
        i < lines.length &&
        lines[i].trim().length > 0 &&
        !lines[i].trim().startsWith("#") &&
        !lines[i].trim().startsWith("|") &&
        !lines[i].trim().startsWith("```") &&
        !/^\s*[-*]\s+/.test(lines[i]) &&
        !/^\s*\d+\.\s+/.test(lines[i])
      ) {
        para.push(lines[i]);
        i += 1;
      }
      nodes.push(
        <p key={key++} className="p2a-sub my-1.5 text-[13px] leading-relaxed">
          {renderInlineMarkdown(para.join(" "))}
        </p>
      );
    }
    return nodes;
  }, [markdown]);

  return <div className="space-y-0.5">{blocks}</div>;
};

export const ArchitectureSpecModal: React.FC<ArchitectureSpecModalProps> = ({
  open,
  api,
  docId,
  docTitle,
  pageId,
  onClose
}) => {
  const [spec, setSpec] = useState<GeneratedArchitectureSpec | null>(null);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [view, setView] = useState<SpecView>("preview");
  const [copied, setCopied] = useState(false);

  useEffect(() => {
    if (!open) return undefined;
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") onClose();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [open, onClose]);

  const runGenerate = useCallback(
    async (mode: "offline" | "ai") => {
      if (!docId) return;
      setLoading(true);
      setError(null);
      try {
        const res = await api.generateArchitectureSpec(docId, {
          mode,
          ...(pageId ? { pageId } : {})
        });
        setSpec(res.spec);
      } catch (err) {
        setError(err instanceof Error ? err.message : `Failed to generate ${mode} specification.`);
      } finally {
        setLoading(false);
      }
    },
    [api, docId, pageId]
  );

  useEffect(() => {
    if (!open || !docId) return;
    setSpec(null);
    void runGenerate("offline");
  }, [open, docId, runGenerate]);

  if (!open) return null;

  const markdown = spec?.markdown ?? "";
  const handleCopy = async () => {
    if (!markdown) return;
    try {
      await navigator.clipboard.writeText(markdown);
      setCopied(true);
      setTimeout(() => setCopied(false), 1600);
    } catch {
      setError("Clipboard copy failed in this browser context.");
    }
  };
  const handleDownload = () => {
    if (!markdown) return;
    const slug = (docTitle || docId || "architecture").toLowerCase().replace(/[^a-z0-9]+/g, "-").replace(/^-|-$/g, "");
    downloadTextFile(`${slug || "architecture"}-spec.md`, markdown, "text/markdown;charset=utf-8");
  };

  return (
    <div
      role="dialog"
      aria-modal="true"
      aria-label="Architecture Specification"
      data-testid="architecture-spec-modal"
      className="fixed inset-0 z-50 flex items-center justify-center bg-black/60 p-4 backdrop-blur-sm"
      onClick={onClose}
    >
      <div
        className="p2a-panel p2a-sh flex max-h-[88vh] w-full max-w-4xl flex-col overflow-hidden rounded-2xl border"
        onClick={(e) => e.stopPropagation()}
      >
        <div className="p2a-bdr flex flex-wrap items-center justify-between gap-2 border-b px-4 py-3">
          <div className="min-w-0">
            <h2 className="p2a-txt truncate text-sm font-bold">Architecture Specification (.md)</h2>
            <p className="p2a-muted truncate text-[11px]">{docTitle || docId}</p>
          </div>
          <div className="flex flex-wrap items-center gap-1.5">
            <button
              type="button"
              data-testid="spec-mode-offline"
              disabled={loading}
              onClick={() => void runGenerate("offline")}
              className={`rounded-lg border px-2.5 py-1 text-[12px] font-medium transition ${
                spec?.mode !== "ai" ? "p2a-btn-accent" : "p2a-btn-card"
              }`}
            >
              Offline (Rust)
            </button>
            <button
              type="button"
              data-testid="spec-mode-ai"
              disabled={loading}
              onClick={() => void runGenerate("ai")}
              className="p2a-ind inline-flex items-center gap-1 rounded-lg border px-2.5 py-1 text-[12px] font-medium transition"
            >
              <IcoSparkles className="h-3.5 w-3.5" />
              <span>Enhance with AI</span>
            </button>
            <button
              type="button"
              data-testid="spec-copy-btn"
              disabled={!markdown}
              onClick={() => void handleCopy()}
              className="p2a-btn-card rounded-lg border px-2.5 py-1 text-[12px] font-medium"
            >
              {copied ? "Copied" : "Copy"}
            </button>
            <button
              type="button"
              data-testid="spec-download-btn"
              disabled={!markdown}
              onClick={handleDownload}
              className="p2a-btn-card inline-flex items-center gap-1 rounded-lg border px-2.5 py-1 text-[12px] font-medium"
            >
              <IcoDownload className="h-3.5 w-3.5" />
              <span>.md</span>
            </button>
            <button
              type="button"
              aria-label="Close Architecture Specification"
              data-testid="spec-close-btn"
              onClick={onClose}
              className="p2a-close rounded-lg border p-1.5"
            >
              <IcoX className="h-4 w-4" />
            </button>
          </div>
        </div>

        {spec ? (
          <div className="p2a-bdr p2a-bg-s flex flex-wrap items-center gap-2 border-b px-4 py-2 text-[11px]">
            <span className="p2a-bdr p2a-bg-ch p2a-txt rounded border px-2 py-0.5 font-mono">
              {spec.mode === "ai" ? `AI · ${spec.model_used ?? "auto"}` : "Deterministic Offline"}
            </span>
            <span className="p2a-bdr p2a-bg-ch p2a-sub rounded border px-2 py-0.5">
              {spec.node_count} nodes · {spec.edge_count} edges · {spec.page_count} page(s)
            </span>
            <span className="p2a-bdr p2a-btn-accent rounded border px-2 py-0.5">
              {spec.open_findings_count} open finding(s)
            </span>
            {typeof spec.estimated_monthly_usd === "number" ? (
              <span className="p2a-badge-success rounded border px-2 py-0.5">
                ${spec.estimated_monthly_usd.toFixed(2)} / mo est.
              </span>
            ) : null}
            <div className="p2a-bdr p2a-bg-ch ml-auto inline-flex rounded-lg border p-0.5">
              <button
                type="button"
                data-testid="spec-view-preview"
                onClick={() => setView("preview")}
                className={`rounded-md px-2 py-0.5 text-[11px] font-medium ${view === "preview" ? "p2a-bg-aws" : "p2a-sub p2a-hov p2a-htxt"}`}
              >
                Preview
              </button>
              <button
                type="button"
                data-testid="spec-view-raw"
                onClick={() => setView("raw")}
                className={`rounded-md px-2 py-0.5 text-[11px] font-medium ${view === "raw" ? "p2a-bg-aws" : "p2a-sub p2a-hov p2a-htxt"}`}
              >
                Raw Markdown
              </button>
            </div>
          </div>
        ) : null}

        {error ? (
          <div role="alert" className="p2a-badge-danger flex items-center justify-between gap-2 border-b px-4 py-2 text-[12px]">
            <span className="inline-flex items-center gap-1.5">
              <IcoAlert className="h-3.5 w-3.5 shrink-0" />
              {error}
            </span>
            <button
              type="button"
              onClick={() => setError(null)}
              className="rounded px-1.5 py-0.5 text-[11px] font-semibold hover:opacity-80"
            >
              Dismiss
            </button>
          </div>
        ) : null}

        <div className="p2a-bg-s min-h-[320px] flex-1 overflow-y-auto px-5 py-4">
          {loading ? (
            <div className="p2a-sub flex h-48 items-center justify-center gap-2 text-[13px]">
              <IcoRefresh className="p2a-aws h-4 w-4 animate-spin" />
              <span>Generating architecture specification...</span>
            </div>
          ) : view === "raw" ? (
            <pre data-testid="spec-raw-markdown" className="p2a-txt font-mono text-[12px] leading-relaxed whitespace-pre-wrap">
              {markdown}
            </pre>
          ) : (
            <SafeMarkdownView markdown={markdown} />
          )}
        </div>
      </div>
    </div>
  );
};
