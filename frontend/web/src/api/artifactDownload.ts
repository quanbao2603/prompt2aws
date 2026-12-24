/**
 * Single shared browser file download helper replacing duplicated Blob download logic
 * across export, Terraform, Pricing, Simulation, and Well-Architected views (`P2-3`).
 */

import type { DocumentApiPort } from "./client";
import { getExportFormatEntry } from "./exportFormatRegistry";
import type {
  CopyableExportFormat,
  ExportArtifactResponse,
  ExportBundleFormat,
  ExportFormat,
  ExportThemePreset,
  ResolvedTheme
} from "./types";

export function downloadBlobArtifact(blob: Blob, filename: string): void {
  const url = URL.createObjectURL(blob);
  const anchor = document.createElement("a");
  anchor.href = url;
  anchor.download = filename;
  document.body.appendChild(anchor);
  anchor.click();
  anchor.remove();
  URL.revokeObjectURL(url);
}

export function downloadBlob(filename: string, data: BlobPart, mimeType: string): void {
  downloadBlobArtifact(new Blob([data], { type: mimeType }), filename);
}

export function downloadTextFile(
  filename: string,
  content: string,
  mimeType = "text/plain;charset=utf-8"
): void {
  downloadBlob(filename, content, mimeType);
}

/**
 * Allowlisted filename extension overrides (`P1-2`). Only exact matches are accepted so an
 * override can never inject path separators, traversal segments or arbitrary suffixes.
 */
const ALLOWED_EXT_OVERRIDES: ReadonlySet<string> = new Set(["drawio.xml", "xml"]);

export function resolveArtifactExtension(format: string, filenameExtOverride?: string): string {
  const override = filenameExtOverride?.trim().toLowerCase();
  if (override && ALLOWED_EXT_OVERRIDES.has(override)) return override;
  return getExportFormatEntry(format)?.ext ?? "txt";
}

const b64ToBytes = (b64: string) => Uint8Array.from(atob(b64), (c) => c.charCodeAt(0));
const resolveTheme = (fmt: string, theme: ResolvedTheme | ExportThemePreset, ov?: ExportThemePreset) =>
  getExportFormatEntry(fmt)?.supportsTheme ? (ov ?? theme) : theme === "light" && !ov ? "light" : "aws_official";

export function triggerArtifactDownload(
  docId: string,
  artifact: ExportArtifactResponse,
  filenameExtOverride?: string
): string {
  const fileName = `${docId}.${resolveArtifactExtension(artifact.format, filenameExtOverride)}`;
  downloadBlob(fileName, artifact.content.encoding === "base64" ? b64ToBytes(artifact.content.data) : artifact.content.data, artifact.mime_type);
  return fileName;
}

export async function execExportArtifact(
  api: Pick<DocumentApiPort, "exportArtifact">,
  docId: string,
  format: ExportFormat,
  theme: ResolvedTheme | ExportThemePreset,
  scale: number,
  pageId?: string,
  filenameExtOverride?: string,
  themeOverride?: ExportThemePreset
): Promise<string> {
  const artifact = await api.exportArtifact(docId, format, {
    theme: resolveTheme(format, theme, themeOverride),
    scale,
    ...(pageId ? { pageId } : {})
  });
  const fileName = triggerArtifactDownload(docId, artifact, filenameExtOverride);
  const warnCount = artifact.validation?.issues?.length ?? 0;
  return `Exported ${format.toUpperCase()} (${artifact.fidelity})${warnCount > 0 ? ` (${warnCount} validation notice(s))` : ""} — downloaded ${fileName}.`;
}

export async function execExportBundle(
  api: Pick<DocumentApiPort, "exportBundle">,
  docId: string,
  format: ExportBundleFormat,
  theme: ResolvedTheme | ExportThemePreset,
  scale: number,
  themeOverride?: ExportThemePreset
): Promise<string> {
  const blob = await api.exportBundle(docId, { format, theme: themeOverride ?? theme, scale });
  const suffix = getExportFormatEntry(format)?.bundleFilenameSuffix ?? `${format}-bundle.zip`;
  downloadBlobArtifact(blob, `${docId}-${suffix}`);
  return `Exported ${format.toUpperCase()} bundle — downloaded ${docId}-${suffix}.`;
}

export async function execCopyArtifact(
  api: Pick<DocumentApiPort, "exportArtifact">,
  docId: string,
  format: CopyableExportFormat,
  theme: ResolvedTheme | ExportThemePreset,
  pageId?: string,
  themeOverride?: ExportThemePreset
): Promise<string> {
  const entry = getExportFormatEntry(format);
  const scale = entry?.copyScale ?? 1.0;
  const artifact = await api.exportArtifact(docId, format, {
    theme: resolveTheme(format, theme, themeOverride),
    scale,
    ...(pageId ? { pageId } : {})
  });
  if (entry?.isBinary && artifact.content.encoding === "base64") {
    const blob = new Blob([b64ToBytes(artifact.content.data)], { type: entry.mimeType });
    if (typeof ClipboardItem !== "undefined" && navigator.clipboard?.write) {
      await navigator.clipboard.write([new ClipboardItem({ [entry.mimeType]: blob })]);
      return `Copied ${entry.label} (${scale}x) image to clipboard.`;
    }
    throw new Error("PNG image clipboard API is unavailable in this browser context.");
  }
  await navigator.clipboard.writeText(artifact.content.data);
  return `Copied ${format.toUpperCase()} to clipboard.`;
}
