import React from "react";

import type { DiscoveryTargetsResponse, WorkspaceIacFileEntry } from "../../../api/types";
import { IdeCodeEditor } from "../../code/IdeCodeView";
import { inferCodeLanguage } from "../../code/syntaxHighlight";
import { IcoDownload } from "../../SvgIcon";
import { OptSel } from "../../workbench/WorkbenchShared";
import {
  DriftLiveCloudPanel,
  type DriftCloudFormState
} from "./DriftLiveCloudPanel";
import { SAMPLE_CFN, SAMPLE_TF, entryPath, type UiIacKind } from "./driftHelpers";

export type LeftSourceTab = "paste" | "workspace" | "cloud";

export interface DriftSourcePanelProps {
  leftTab: LeftSourceTab;
  onTabChange: (tab: LeftSourceTab) => void;
  sourceKind: UiIacKind;
  content: string;
  originLabel: string;
  loading: boolean;
  pendingTemplateKind?: UiIacKind | null;
  workspaceFiles: WorkspaceIacFileEntry[];
  selectedPath: string;
  workspaceContent: string;
  workspaceLoading?: boolean;
  cloudForm: DriftCloudFormState;
  onCloudFormChange: (next: DriftCloudFormState) => void;
  loadDiscoveryTargets?: () => Promise<DiscoveryTargetsResponse>;
  onFormatChange: (next: UiIacKind) => void;
  onUploadClick: () => void;
  onContentChange: (next: string) => void;
  onLoadSample: () => void;
  onReplaceWithSample?: () => void;
  onKeepCurrent?: () => void;
  onSelectWorkspacePath: (path: string) => void;
  onEditWorkspaceCopy?: () => void;
}

export const DriftSourcePanel: React.FC<DriftSourcePanelProps> = ({
  leftTab,
  onTabChange,
  sourceKind,
  content,
  originLabel,
  pendingTemplateKind,
  workspaceFiles,
  selectedPath,
  workspaceContent,
  workspaceLoading,
  cloudForm,
  onCloudFormChange,
  loadDiscoveryTargets,
  onFormatChange,
  onUploadClick,
  onContentChange,
  onLoadSample,
  onReplaceWithSample,
  onKeepCurrent,
  onSelectWorkspacePath,
  onEditWorkspaceCopy
}) => {
  const isSample =
    (sourceKind === "cloudformation" && content === SAMPLE_CFN) ||
    (sourceKind !== "cloudformation" && content === SAMPLE_TF);

  return (
    <div className="p2a-card flex h-full min-h-0 flex-1 flex-col overflow-hidden rounded border">
      {/* Step 1: 3 clear source tabs */}
      <div className="flex flex-wrap items-center justify-between gap-2 border-b p2a-bdr px-2.5 py-1.5">
        <div className="flex gap-1">
          <button
            type="button"
            onClick={() => onTabChange("paste")}
            className={`rounded px-2 py-1 p2a-sm font-semibold ${
              leftTab === "paste" ? "p2a-navy" : "p2a-sub"
            }`}
          >
            Paste / Upload
          </button>
          <button
            type="button"
            onClick={() => onTabChange("workspace")}
            className={`rounded px-2 py-1 p2a-sm font-semibold ${
              leftTab === "workspace" ? "p2a-navy" : "p2a-sub"
            }`}
          >
            Workspace File{workspaceFiles.length > 0 ? ` (${workspaceFiles.length})` : ""}
          </button>
          <button
            type="button"
            onClick={() => onTabChange("cloud")}
            className={`rounded px-2 py-1 p2a-sm font-semibold ${
              leftTab === "cloud" ? "p2a-navy" : "p2a-sub"
            }`}
          >
            AWS / MiniStack
          </button>
        </div>
      </div>

      {leftTab === "cloud" ? (
        <DriftLiveCloudPanel
          form={cloudForm}
          onFormChange={onCloudFormChange}
          loadDiscoveryTargets={loadDiscoveryTargets}
        />
      ) : null}

      {leftTab === "paste" ? (
        <>
          <div className="flex flex-wrap items-center gap-1.5 border-b p2a-bdr p2a-bg-s px-2.5 py-1.5">
            <OptSel
              ariaLabel="IaC Source Format"
              value={sourceKind}
              onChange={(v) => onFormatChange(v as UiIacKind)}
              options={[
                ["terraform", "Terraform (.tf)"],
                ["tfjson", "TF JSON"],
                ["cloudformation", "CloudFormation"]
              ]}
            />
            <button
              type="button"
              onClick={onUploadClick}
              className="p2a-ctl inline-flex items-center gap-1 p2a-xs font-medium"
            >
              <IcoDownload className="h-3 w-3" style={{ transform: "rotate(180deg)" }} /> Upload IaC
            </button>
            {!isSample ? (
              <button
                type="button"
                onClick={onLoadSample}
                className="rounded border p2a-bdr px-1.5 py-0.5 p2a-xs p2a-tinf"
              >
                Load sample
              </button>
            ) : null}
            <span className="ml-auto truncate font-mono p2a-xs p2a-muted" title={originLabel}>
              {originLabel}
            </span>
          </div>

          {pendingTemplateKind ? (
            <div className="flex flex-wrap items-center justify-between gap-2 border-b p2a-bdr p2a-bg-s px-3 py-2 p2a-xs p2a-sub">
              <span>
                Switched format to <strong className="p2a-txt">{pendingTemplateKind}</strong>. Keep your current
                code or load the default sample?
              </span>
              <div className="flex items-center gap-1.5">
                <button
                  type="button"
                  onClick={onReplaceWithSample}
                  className="rounded p2a-btn-accent px-2 py-0.5 font-semibold"
                >
                  Replace with sample
                </button>
                <button
                  type="button"
                  onClick={onKeepCurrent}
                  className="rounded border p2a-bdr px-2 py-0.5 font-medium"
                >
                  Keep current
                </button>
              </div>
            </div>
          ) : null}

          <IdeCodeEditor
            ariaLabel="External IaC Source Content"
            value={content}
            onChange={onContentChange}
            language={inferCodeLanguage(sourceKind)}
          />
        </>
      ) : null}

      {leftTab === "workspace" ? (
        workspaceFiles.length === 0 ? (
          <div className="flex flex-1 flex-col items-center justify-center gap-2 p-6 text-center p2a-sm p2a-muted">
            <p className="font-semibold p2a-txt">No IaC files found in this workspace</p>
            <p>
              Drop <code className="font-mono">.tf</code>, <code className="font-mono">.yaml</code>, or{" "}
              <code className="font-mono">.json</code> files into your workspace folder, or switch to{" "}
              <strong>Paste / Upload</strong>.
            </p>
          </div>
        ) : (
          <>
            <div className="flex flex-wrap items-center gap-1.5 border-b p2a-bdr p2a-bg-s px-2.5 py-1.5">
              <span className="p2a-xs font-semibold p2a-sub">File:</span>
              <OptSel
                ariaLabel="Workspace IaC File"
                testId="drift-workspace-select"
                value={selectedPath}
                onChange={onSelectWorkspacePath}
                className="min-w-0 flex-1 p2a-xs"
                options={workspaceFiles.map((f) => {
                  const p = entryPath(f);
                  return [p, p] as const;
                })}
              />
              {onEditWorkspaceCopy && workspaceContent ? (
                <button
                  type="button"
                  onClick={onEditWorkspaceCopy}
                  className="ml-auto rounded border p2a-bdr px-2 py-0.5 p2a-xs p2a-tinf"
                  title="Copy file content into Paste / Upload editor to modify locally"
                >
                  Edit copy
                </button>
              ) : null}
            </div>
            <p className="border-b p2a-bdr px-3 py-1.5 p2a-xs p2a-muted">
              Preview of the file on disk. Click <strong>Compare File</strong> above to compare; comparing a{" "}
              <code className="font-mono">.tf</code> file also enables Diagram → IaC writeback.
            </p>
            <IdeCodeEditor
              ariaLabel="Workspace IaC File Content"
              readOnly
              value={workspaceLoading ? "Loading file..." : workspaceContent || "Select a file to preview..."}
              language={workspaceLoading || !workspaceContent ? "plain" : inferCodeLanguage(undefined, selectedPath)}
            />
          </>
        )
      ) : null}
    </div>
  );
};
