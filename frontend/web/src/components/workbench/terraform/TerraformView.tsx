import React, { useCallback } from "react";

import { downloadTextFile } from "../../../api/artifactDownload";
import type { GovernanceApiPort, WorkbenchApiPort } from "../../../api/client";
import type {
  ArchitectureDocument,
  IacEmitSettings,
  SessionModelProfile,
  TerraformBundle
} from "../../../api/types";
import { DismissibleBanner } from "../../shell/DismissibleBanner";
import { EmptyWorkbenchNotice, WorkbenchError } from "../WorkbenchShared";
import { TerraformAiEnhancePanel } from "./TerraformAiEnhancePanel";
import { TerraformCodeTab } from "./TerraformCodeTab";
import { TerraformHeaderBar } from "./TerraformHeaderBar";
import { TerraformResourcesTab } from "./TerraformResourcesTab";
import { TerraformSettingsTab } from "./TerraformSettingsTab";
import { TerraformValidationPanel } from "./TerraformValidationPanel";
import { DEFAULT_IAC_SETTINGS, useTerraformWorkbench } from "./TerraformWorkbenchState";

export interface TerraformViewProps {
  api: WorkbenchApiPort & Partial<Pick<GovernanceApiPort, "validateIac">>;
  docId: string;
  docRevision?: number;
  activePageId?: string;
  document?: ArchitectureDocument | null;
  cachedBundle?: { key: string; bundle: TerraformBundle } | null;
  onCacheBundle?: (entry: { key: string; bundle: TerraformBundle }) => void;
  onHighlightNodes?: (ids: string[]) => void;
  onJumpToCanvas?: () => void;
  sessionModels?: SessionModelProfile[];
  selectedModelKey?: string;
  onSelectModelKey?: (key: string) => void;
  onOpenApiKeys?: () => void;
}

const IAC_HEADINGS = {
  terraform: "Terraform HCL Baseline",
  cloudformation: "CloudFormation YAML",
  cdk: "AWS CDK TypeScript"
} as const;

export const TerraformWorkbenchView: React.FC<TerraformViewProps> = ({
  api,
  docId,
  docRevision = 0,
  activePageId,
  document,
  cachedBundle,
  onCacheBundle,
  onHighlightNodes,
  onJumpToCanvas,
  sessionModels,
  selectedModelKey,
  onSelectModelKey,
  onOpenApiKeys
}) => {
  const tf = useTerraformWorkbench({
    api,
    docId,
    docRevision,
    activePageId,
    document,
    cachedBundle,
    onCacheBundle
  });

  const handleHighlightOnCanvas = useCallback(
    (id: string) => {
      onHighlightNodes?.([id]);
      onJumpToCanvas?.();
    },
    [onHighlightNodes, onJumpToCanvas]
  );

  if (!docId) return <EmptyWorkbenchNotice title="Terraform HCL Baseline" />;
  if (!tf.bundle && tf.error) return <WorkbenchError message={tf.error} onDismiss={() => tf.setError(null)} />;
  if (!tf.bundle) return <div className="p-6 text-sm p2a-muted">Generating IaC...</div>;

  const settingsInitial: IacEmitSettings = {
    ...DEFAULT_IAC_SETTINGS,
    project_name: docId,
    region: document?.meta?.default_region ?? "us-east-1"
  };

  const resetEnhancementState = () => {
    tf.setEnhancement(null);
    tf.setViewMode("enhanced");
    tf.setValidation(null);
    tf.setHighlightTarget(null);
  };

  return (
    <div className="p2a-panel flex h-full flex-col p-4">
      <TerraformHeaderBar
        heading={IAC_HEADINGS[tf.format]}
        mappedCount={tf.bundle.mapped_resources.length}
        unmappedCount={tf.bundle.unmapped_ids.length}
        effectiveRegion={tf.effectiveRegion}
        customized={tf.customized}
        format={tf.format}
        onSelectFormat={tf.setFormat}
        loading={tf.loading}
        aiOpen={tf.aiOpen}
        onToggleAiOpen={() => tf.setAiOpen((v) => !v)}
        showValidateHcl={tf.format === "terraform" && Boolean(api.validateIac)}
        validating={tf.validating}
        onValidateHcl={() => void tf.handleValidateHcl()}
        copied={tf.copied}
        onCopy={() => void tf.handleCopy()}
        activeFile={tf.activeFile}
        onDownloadActiveFile={() =>
          downloadTextFile(tf.activeFile, tf.content, "text/plain;charset=utf-8")
        }
        zipping={tf.zipping}
        onDownloadZip={() => void tf.handleDownloadZip()}
        subTab={tf.subTab}
        onSelectSubTab={tf.setSubTab}
        isMultiPage={tf.isMultiPage}
        pageScope={tf.pageScope}
        onSelectPageScope={tf.setScopeForCurrentDoc}
        enhancement={tf.enhancement}
        viewMode={tf.viewMode}
      />

      {tf.error ? (
        <DismissibleBanner tone="danger" className="mb-3" onDismiss={() => tf.setError(null)}>
          {tf.error}
        </DismissibleBanner>
      ) : null}
      {tf.notice ? (
        <DismissibleBanner tone="success" className="mb-3" onDismiss={() => tf.setNotice(null)}>
          {tf.notice}
        </DismissibleBanner>
      ) : null}

      <TerraformAiEnhancePanel
        open={tf.aiOpen}
        busy={tf.aiBusy}
        error={tf.aiError}
        onDismissError={() => tf.setAiError(null)}
        enhancement={tf.enhancement}
        viewMode={tf.viewMode}
        onChangeViewMode={tf.setViewMode}
        onDiscard={() => {
          resetEnhancementState();
          tf.setNotice(null);
        }}
        format={tf.format}
        sessionModels={sessionModels}
        selectedModelKey={selectedModelKey}
        onSelectModelKey={onSelectModelKey}
        onOpenApiKeys={onOpenApiKeys}
        onRun={(modelKey, instructions) => void tf.handleRunAiEnhance(modelKey, instructions)}
        onClose={() => tf.setAiOpen(false)}
      />

      {tf.validation && tf.subTab === "code" ? (
        <div className="mb-2.5">
          <TerraformValidationPanel
            report={tf.validation.report}
            filesValidated={tf.validation.filesValidated}
            onJumpToDiagnostic={(file, line) => tf.jumpToCodeLocation(file, line)}
            onDismiss={() => tf.setValidation(null)}
          />
        </div>
      ) : null}

      {tf.subTab === "resources" ? (
        <TerraformResourcesTab
          mappedResources={tf.bundle.mapped_resources}
          unmappedIds={tf.bundle.unmapped_ids}
          warnings={tf.bundle.warnings}
          files={tf.effectiveFiles}
          document={document}
          activePageId={activePageId}
          allPages={tf.wantsAllPages}
          onOpenFile={(fileName, line) => tf.jumpToCodeLocation(fileName, line)}
          onHighlightNode={onHighlightNodes ? handleHighlightOnCanvas : undefined}
        />
      ) : null}

      {tf.subTab === "settings" ? (
        <TerraformSettingsTab
          initial={settingsInitial}
          active={tf.activeSettings}
          isCustomized={tf.customized}
          busy={tf.loading}
          format={tf.format}
          onApply={(next) => {
            tf.setSettingsForCurrentDoc(next);
            resetEnhancementState();
            tf.setNotice("Regenerated IaC with custom settings.");
          }}
          onReset={() => {
            tf.setSettingsForCurrentDoc(DEFAULT_IAC_SETTINGS);
            resetEnhancementState();
            tf.setNotice(null);
          }}
        />
      ) : null}

      {tf.subTab === "code" ? (
        <TerraformCodeTab
          fileNames={tf.fileNames}
          activeFile={tf.activeFile}
          onSelectFile={(name) => {
            tf.setActiveFile(name);
            tf.setHighlightTarget(null);
          }}
          content={tf.content}
          baselineContent={tf.bundle.files[tf.activeFile]}
          codeLang={tf.codeLang}
          lineCount={tf.lineCount}
          enhancement={tf.enhancement}
          viewMode={tf.viewMode}
          highlightLine={tf.activeHighlightLine}
          highlightRequestKey={tf.activeHighlightKey}
          loading={tf.loading}
        />
      ) : null}
    </div>
  );
};

export default TerraformWorkbenchView;
