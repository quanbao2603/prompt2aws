/**
 * Single shared browser file download helper replacing duplicated Blob download logic
 * across export, Terraform, Pricing, Simulation, and Well-Architected views (`P2-3`).
 */

import type { DocumentApiPort } from "./client";
import type { ExportArtifactResponse, ExportBundleFormat, ExportFormat, ResolvedTheme } from "./types";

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

export function triggerArtifactDownload(docId: string, artifact: ExportArtifactResponse): void {
  const ext = EXPORT_EXT_MAP[artifact.format.toLowerCase()] ?? "txt";
  const fileName = `${docId}.${ext}`;

  if (artifact.content.encoding === "base64") {
    const binary = atob(artifact.content.data);
    const bytes = new Uint8Array(binary.length);
    for (let i = 0; i < binary.length; i += 1) {
      bytes[i] = binary.charCodeAt(i);
    }
    downloadBlob(fileName, bytes, artifact.mime_type);
    return;
  }

  downloadBlob(fileName, artifact.content.data, artifact.mime_type);
}

export async function execExportArtifact(
  api: DocumentApiPort,
  docId: string,
  format: ExportFormat,
  theme: ResolvedTheme,
  scale: number,
  pageId?: string
): Promise<string> {
  const artifact = await api.exportArtifact(docId, format, { theme, scale, ...(pageId ? { pageId } : {}) });
  triggerArtifactDownload(docId, artifact);
  const warnCount = artifact.validation?.issues?.length ?? 0;
  return `Exported ${format.toUpperCase()} (${artifact.fidelity})${warnCount > 0 ? ` (${warnCount} validation notice(s))` : ""} — downloaded file.`;
}

export async function execExportBundle(
  api: DocumentApiPort,
  docId: string,
  format: ExportBundleFormat,
  theme: ResolvedTheme,
  scale: number
): Promise<string> {
  const blob = await api.exportBundle(docId, { format, theme, scale });
  const suffix = format === "png_zip" ? "png-bundle.zip" : "svg-bundle.zip";
  downloadBlobArtifact(blob, `${docId}-${suffix}`);
  return `Exported ${format.toUpperCase()} bundle — downloaded ${docId}-${suffix}.`;
}
