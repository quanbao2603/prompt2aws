import React from "react";

import type { IacAiEnhanceResponse } from "../../../api/types";
import { IdeCodeView } from "../../code/IdeCodeView";
import { LANGUAGE_LABEL, type CodeLanguage } from "../../code/syntaxHighlight";
import { IcoAlert } from "../../SvgIcon";
import type { TerraformAiViewMode } from "./TerraformAiEnhancePanel";
import { TerraformDiffView } from "./TerraformDiffView";

export interface TerraformCodeTabProps {
  fileNames: string[];
  activeFile: string;
  onSelectFile: (name: string) => void;
  content: string;
  baselineContent?: string;
  codeLang: CodeLanguage;
  lineCount: number;
  enhancement: IacAiEnhanceResponse | null;
  viewMode: TerraformAiViewMode;
  highlightLine: number | null;
  highlightRequestKey: number;
  loading: boolean;
}

export const TerraformCodeTab: React.FC<TerraformCodeTabProps> = ({
  fileNames,
  activeFile,
  onSelectFile,
  content,
  baselineContent,
  codeLang,
  lineCount,
  enhancement,
  viewMode,
  highlightLine,
  highlightRequestKey,
  loading
}) => {
  const changedSet = new Set(enhancement?.changed_files ?? []);
  const showAiMarkers = Boolean(enhancement && viewMode !== "baseline");

  return (
    <>
      <div className="flex items-center justify-between gap-2 rounded-t-lg border border-b-0 p2a-bdr p2a-bg-s px-2 pt-1.5 pb-1">
        <div className="flex flex-wrap gap-1">
          {fileNames.map((name) => (
            <button
              key={name}
              type="button"
              onClick={() => onSelectFile(name)}
              className={`inline-flex items-center gap-1.5 rounded-md px-3 py-1.5 font-mono text-xs font-medium ${
                activeFile === name ? "bg-slate-900 p2a-aws" : "p2a-sub p2a-hov"
              }`}
            >
              {name}
              {showAiMarkers && changedSet.has(name) ? (
                <span
                  className="h-1.5 w-1.5 rounded-full bg-emerald-400"
                  title="Modified by AI Enhance"
                />
              ) : null}
            </button>
          ))}
        </div>
        <span className="shrink-0 font-mono p2a-xs p2a-muted">
          {enhancement && viewMode === "diff"
            ? "DIFF"
            : LANGUAGE_LABEL[codeLang]}{" "}
          · {lineCount} lines
        </span>
      </div>

      {enhancement && viewMode === "diff" ? (
        <TerraformDiffView
          before={baselineContent}
          after={content}
          fileName={activeFile}
        />
      ) : (
        <IdeCodeView
          code={content}
          language={codeLang}
          showLineNumbers
          fillHeight
          highlightLine={highlightLine}
          highlightRequestKey={highlightRequestKey}
          className="rounded-b-lg rounded-t-none"
        />
      )}

      <div className="mt-1.5 flex flex-wrap items-center justify-between gap-2 p2a-xs p2a-muted">
        <span className="inline-flex items-center gap-1">
          <IcoAlert className="h-3 w-3" /> Safe starter baseline (read-only) · Validate locally with{" "}
          <code className="font-mono">terraform plan</code> before applying.
        </span>
        {loading ? <span>Refreshing...</span> : null}
      </div>
    </>
  );
};
