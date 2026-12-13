/**
 * Single shared browser file download helper replacing duplicated Blob download logic
 * across export, Terraform, Pricing, Simulation, and Well-Architected views (`P2-3`).
 */

import type { DocumentApiPort } from "./client";
import type {
  ExportArtifactResponse,
  ExportBundleFormat,
  ExportFormat,
  ExportThemePreset,
  ResolvedTheme
} from "./types";

const EXPORT_EXT_MAP: Record<string, string> = {
  svg: "svg",
  png: "png",
  drawio: "drawio",
  drawio_multipage: "drawio",
  mermaid: "mmd",
  yaml: "p2a.yaml",
  json: "p2a.json",
  svg_zip: "zip",
  png_zip: "zip"
};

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
  return EXPORT_EXT_MAP[format.toLowerCase()] ?? "txt";
}

export function triggerArtifactDownload(
  docId: string,
  artifact: ExportArtifactResponse,
  filenameExtOverride?: string
): string {
  const ext = resolveArtifactExtension(artifact.format, filenameExtOverride);
  const fileName = `${docId}.${ext}`;

  if (artifact.content.encoding === "base64") {
    const binary = atob(artifact.content.data);
    const bytes = new Uint8Array(binary.length);
    for (let i = 0; i < binary.length; i += 1) {
      bytes[i] = binary.charCodeAt(i);
    }
    downloadBlob(fileName, bytes, artifact.mime_type);
    return fileName;
  }

  downloadBlob(fileName, artifact.content.data, artifact.mime_type);
  return fileName;
}

const THEMED_EXPORT_FORMATS: ReadonlySet<string> = new Set(["svg", "png", "svg_zip", "png_zip"]);

export async function execExportArtifact(
  api: DocumentApiPort,
  docId: string,
  format: ExportFormat,
  theme: ResolvedTheme | ExportThemePreset,
  scale: number,
  pageId?: string,
  filenameExtOverride?: string,
  themeOverride?: ExportThemePreset
): Promise<string> {
  const effectiveTheme = THEMED_EXPORT_FORMATS.has(format.toLowerCase())
    ? (themeOverride ?? theme)
    : theme === "light" && !themeOverride
      ? "light"
      : "aws_official";
  const artifact = await api.exportArtifact(docId, format, {
    theme: effectiveTheme,
    scale,
    ...(pageId ? { pageId } : {})
  });
  const fileName = triggerArtifactDownload(docId, artifact, filenameExtOverride);
  const warnCount = artifact.validation?.issues?.length ?? 0;
  return `Exported ${format.toUpperCase()} (${artifact.fidelity})${warnCount > 0 ? ` (${warnCount} validation notice(s))` : ""} — downloaded ${fileName}.`;
}

export async function execExportBundle(
  api: DocumentApiPort,
  docId: string,
  format: ExportBundleFormat,
  theme: ResolvedTheme | ExportThemePreset,
  scale: number,
  themeOverride?: ExportThemePreset
): Promise<string> {
  const blob = await api.exportBundle(docId, { format, theme: themeOverride ?? theme, scale });
  const suffix = format === "png_zip" ? "png-bundle.zip" : "svg-bundle.zip";
  downloadBlobArtifact(blob, `${docId}-${suffix}`);
  return `Exported ${format.toUpperCase()} bundle — downloaded ${docId}-${suffix}.`;
}
