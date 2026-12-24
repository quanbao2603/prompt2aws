/**
 * Stateful workbench controller for `TerraformView` (format/scope/settings, bundle loading,
 * HCL validation, ZIP downloads, and AI enhance flow).
 * Filename starts with capital `Terraform` so Vite routes it into `workbench-terraform`.
 */

import { useCallback, useEffect, useMemo, useState } from "react";

import { downloadBlobArtifact } from "../../../api/artifactDownload";
import type { GovernanceApiPort, WorkbenchApiPort } from "../../../api/client";
import type {
  ArchitectureDocument,
  HclValidationReport,
  IacAiEnhanceResponse,
  IacBundleQueryOptions,
  IacEmitSettings,
  IacTargetFormat,
  TerraformBundle
} from "../../../api/types";
import { parseModelSelectionKey } from "../../../api/modelSelection";
import { inferCodeLanguage } from "../../code/syntaxHighlight";
import { errMsg } from "../WorkbenchShared";
import type { TerraformAiViewMode } from "./TerraformAiEnhancePanel";
import type { TerraformSubTab } from "./TerraformHeaderBar";

export const DEFAULT_IAC_SETTINGS: IacEmitSettings = {
  project_name: "",
  region: "",
  environment: "",
  provider_version: "",
  include_default_tags: false,
  extra_tags: {}
};

export function isSettingsCustomized(s: IacEmitSettings): boolean {
  return Boolean(
    s.project_name.trim() ||
      s.region.trim() ||
      s.environment.trim() ||
      s.provider_version.trim() ||
      s.include_default_tags ||
      Object.keys(s.extra_tags).length > 0
  );
}

function pickDefaultFile(names: string[], files: Record<string, string>, prev: string): string {
  if (names.length === 0) return "";
  if (prev && files[prev]) return prev;
  for (const candidate of ["main.tf", "template.yaml", "lib/architecture-stack.ts"]) {
    if (names.includes(candidate)) return candidate;
  }
  return names[0];
}

export interface TerraformControllerInput {
  api: WorkbenchApiPort & Partial<Pick<GovernanceApiPort, "validateIac">>;
  docId: string;
  docRevision: number;
  activePageId?: string;
  document?: ArchitectureDocument | null;
  cachedBundle?: { key: string; bundle: TerraformBundle } | null;
  onCacheBundle?: (entry: { key: string; bundle: TerraformBundle }) => void;
}

export function useTerraformWorkbench({
  api,
  docId,
  docRevision,
  activePageId,
  document,
  cachedBundle,
  onCacheBundle
}: TerraformControllerInput) {
  const [format, setFormat] = useState<IacTargetFormat>("terraform");
  const [subTab, setSubTab] = useState<TerraformSubTab>("code");
  const [bundle, setBundle] = useState<TerraformBundle | null>(cachedBundle?.bundle ?? null);
  const [activeFile, setActiveFile] = useState("main.tf");
  const [loading, setLoading] = useState(false);
  const [zipping, setZipping] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const [copied, setCopied] = useState(false);

  const [settingsByDoc, setSettingsByDoc] = useState<{ docId: string; value: IacEmitSettings }>({
    docId,
    value: DEFAULT_IAC_SETTINGS
  });
  const activeSettings = settingsByDoc.docId === docId ? settingsByDoc.value : DEFAULT_IAC_SETTINGS;
  const customized = useMemo(() => isSettingsCustomized(activeSettings), [activeSettings]);
  const settingsKey = useMemo(() => JSON.stringify(activeSettings), [activeSettings]);

  const [scopeState, setScopeState] = useState<{ docId: string; scope: "active" | "all" }>({
    docId,
    scope: "active"
  });
  const pageScope = scopeState.docId === docId ? scopeState.scope : "active";

  const [validation, setValidation] = useState<{ report: HclValidationReport; filesValidated: number } | null>(null);
  const [validating, setValidating] = useState(false);
  const [aiOpen, setAiOpen] = useState(false);
  const [aiBusy, setAiBusy] = useState(false);
  const [aiError, setAiError] = useState<string | null>(null);
  const [enhancement, setEnhancement] = useState<IacAiEnhanceResponse | null>(null);
  const [viewMode, setViewMode] = useState<TerraformAiViewMode>("enhanced");
  const [highlightTarget, setHighlightTarget] = useState<{ file: string; line: number; seq: number } | null>(null);

  const pages = document?.pages ?? [];
  const isMultiPage = pages.length > 1;
  const wantsAllPages = isMultiPage && pageScope === "all";
  const needsPageParam =
    !wantsAllPages &&
    Boolean(activePageId) &&
    (isMultiPage || (Boolean(pages[0]?.id) && activePageId !== pages[0]?.id));
  const scopeKey = wantsAllPages ? "all" : (activePageId ?? "default");

  useEffect(() => {
    setEnhancement(null);
    setViewMode("enhanced");
    setValidation(null);
    setAiError(null);
    setError(null);
    setNotice(null);
    setHighlightTarget(null);
  }, [docId, docRevision, format, activePageId, pageScope]);

  useEffect(() => {
    if (!docId) return undefined;
    const key = `${docId}:${docRevision}:${format}:${scopeKey}:${customized ? settingsKey : "default"}`;
    if (cachedBundle && cachedBundle.key === key) {
      setBundle(cachedBundle.bundle);
      const names = Object.keys(cachedBundle.bundle.files);
      setActiveFile((prev) => pickDefaultFile(names, cachedBundle.bundle.files, prev));
      return undefined;
    }
    let active = true;
    setLoading(true);
    setError(null);
    const hasOpts = customized || wantsAllPages || needsPageParam;
    const opts: IacBundleQueryOptions | undefined = hasOpts
      ? {
          ...(customized ? activeSettings : {}),
          ...(wantsAllPages ? { allPages: true } : {}),
          ...(needsPageParam && activePageId ? { pageId: activePageId } : {})
        }
      : undefined;
    const req =
      format === "terraform"
        ? opts
          ? api.getTerraformBundle(docId, opts)
          : api.getTerraformBundle(docId)
        : opts
          ? api.getIacBundle(docId, format, opts)
          : api.getIacBundle(docId, format);
    void req
      .then((b) => {
        if (!active) return;
        setBundle(b);
        onCacheBundle?.({ key, bundle: b });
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
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [api, docId, docRevision, format, scopeKey, customized, settingsKey, cachedBundle, onCacheBundle]);

  const effectiveFiles = useMemo(() => {
    if (enhancement && viewMode !== "baseline") return enhancement.files;
    return bundle?.files ?? {};
  }, [viewMode, enhancement, bundle]);

  const fileNames = Object.keys(effectiveFiles);
  const content = effectiveFiles[activeFile] ?? effectiveFiles[fileNames[0] ?? ""] ?? "";
  const normalizedLines = content.replace(/\r\n/g, "\n").replace(/\n$/, "").split("\n");
  const lineCount = content ? normalizedLines.length : 0;
  const codeLang = inferCodeLanguage(format, activeFile);
  const effectiveRegion = activeSettings.region.trim() || document?.meta?.default_region || "us-east-1";
  const activeHighlightLine = highlightTarget && highlightTarget.file === activeFile ? highlightTarget.line : null;
  const activeHighlightKey = highlightTarget && highlightTarget.file === activeFile ? highlightTarget.seq : 0;

  const setSettingsForCurrentDoc = (next: IacEmitSettings) => setSettingsByDoc({ docId, value: next });
  const setScopeForCurrentDoc = (scope: "active" | "all") => setScopeState({ docId, scope });

  const handleCopy = useCallback(async () => {
    try {
      await navigator.clipboard.writeText(content);
      setCopied(true);
      setTimeout(() => setCopied(false), 1500);
    } catch {
      // Clipboard unavailable in restricted context.
    }
  }, [content]);

  const jumpToCodeLocation = useCallback(
    (file: string, line?: number) => {
      setSubTab("code");
      if (effectiveFiles[file]) setActiveFile(file);
      if (viewMode === "diff") setViewMode("enhanced");
      if (line && line > 0) {
        setHighlightTarget((prev) => ({ file, line, seq: (prev?.seq ?? 0) + 1 }));
      } else {
        setHighlightTarget(null);
      }
    },
    [effectiveFiles, viewMode]
  );

  const handleDownloadZip = async () => {
    if (zipping || loading) return;
    setZipping(true);
    setError(null);
    try {
      const opts: IacBundleQueryOptions = {
        ...(customized ? activeSettings : {}),
        ...(wantsAllPages ? { allPages: true } : {}),
        ...(needsPageParam && activePageId ? { pageId: activePageId } : {})
      };
      if (enhancement && viewMode !== "baseline" && api.downloadCustomIacZip) {
        const blob = await api.downloadCustomIacZip(docId, format, enhancement.files);
        downloadBlobArtifact(blob, `${docId}-${format}-ai-enhanced.zip`);
      } else if (customized || wantsAllPages || needsPageParam) {
        const blob = await api.downloadIacBundleZip(
          docId,
          format,
          wantsAllPages ? undefined : activePageId,
          opts
        );
        downloadBlobArtifact(blob, `${docId}-${format}-custom-iac.zip`);
      } else {
        const blob = activePageId
          ? await api.downloadIacBundleZip(docId, format, activePageId)
          : await api.downloadIacBundleZip(docId, format);
        downloadBlobArtifact(blob, `${docId}-${format}-iac.zip`);
      }
    } catch (err) {
      setError(errMsg(err));
    } finally {
      setZipping(false);
    }
  };

  const handleValidateHcl = async () => {
    if (!api.validateIac || validating) return;
    setValidating(true);
    setError(null);
    try {
      const res = await api.validateIac(docId, effectiveFiles);
      setValidation({ report: res.report, filesValidated: res.files_validated });
    } catch (err) {
      setError(errMsg(err));
    } finally {
      setValidating(false);
    }
  };

  const handleRunAiEnhance = async (modelKey: string, instructions: string) => {
    if (!api.enhanceIacWithAi) {
      setAiError("AI Enhance endpoint is unavailable in this client configuration.");
      return;
    }
    setAiBusy(true);
    setAiError(null);
    try {
      const res = await api.enhanceIacWithAi(docId, {
        format,
        ...(wantsAllPages ? { all_pages: true } : activePageId ? { page_id: activePageId } : {}),
        instructions: instructions.trim() || undefined,
        ...(activeSettings.project_name.trim() ? { project_name: activeSettings.project_name.trim() } : {}),
        ...(activeSettings.region.trim() ? { region: activeSettings.region.trim() } : {}),
        ...(activeSettings.environment.trim() ? { environment: activeSettings.environment.trim() } : {}),
        ...(activeSettings.provider_version.trim() ? { provider_version: activeSettings.provider_version.trim() } : {}),
        ...(activeSettings.include_default_tags ? { include_default_tags: true } : {}),
        ...(Object.keys(activeSettings.extra_tags).length > 0 ? { extra_tags: activeSettings.extra_tags } : {}),
        ...parseModelSelectionKey(modelKey)
      });
      setEnhancement(res);
      setViewMode("enhanced");
      setNotice(`AI Enhanced (${res.changed_files.length} file(s) updated). Review and verify before applying.`);
      if (res.changed_files.length > 0 && !res.files[activeFile] && res.files[res.changed_files[0]]) {
        setActiveFile(res.changed_files[0]);
      }
      if (res.hcl_validation && res.hcl_validation.diagnostics.length > 0) {
        const tfFiles = Object.keys(res.files).filter((f) => f.endsWith(".tf")).length;
        setValidation({ report: res.hcl_validation, filesValidated: tfFiles });
        const firstErr =
          res.hcl_validation.diagnostics.find((d) => d.severity === "error") ??
          res.hcl_validation.diagnostics[0];
        if (firstErr && res.files[firstErr.file]) {
          setActiveFile(firstErr.file);
          setHighlightTarget((prev) => ({ file: firstErr.file, line: firstErr.line, seq: (prev?.seq ?? 0) + 1 }));
        }
      } else {
        setValidation(null);
      }
    } catch (err) {
      setAiError(errMsg(err));
    } finally {
      setAiBusy(false);
    }
  };

  return {
    format, setFormat,
    subTab, setSubTab,
    bundle, activeFile, setActiveFile,
    loading, zipping, error, setError, notice, setNotice, copied,
    activeSettings, customized,
    pageScope, setScopeForCurrentDoc, setSettingsForCurrentDoc,
    isMultiPage, wantsAllPages,
    validation, setValidation, validating,
    aiOpen, setAiOpen, aiBusy, aiError, setAiError,
    enhancement, setEnhancement,
    viewMode, setViewMode,
    setHighlightTarget,
    effectiveFiles, fileNames, content, lineCount, codeLang, effectiveRegion,
    activeHighlightLine, activeHighlightKey,
    handleCopy, jumpToCodeLocation, handleDownloadZip, handleValidateHcl, handleRunAiEnhance
  };
}
