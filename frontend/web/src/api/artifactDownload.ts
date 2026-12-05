/**
 * Single shared browser file download helper replacing duplicated Blob download logic
 * across export, Terraform, Pricing, Simulation, and Well-Architected views (`P2-3`).
 */

import type { ExportArtifactResponse } from "./types";

const EXPORT_EXT_MAP: Record<string, string> = {
  svg: "svg",
  png: "png",
  drawio: "drawio",
  mermaid: "mmd"
};

export function downloadBlob(filename: string, data: BlobPart, mimeType: string): void {
  const blob = new Blob([data], { type: mimeType });
  const url = URL.createObjectURL(blob);
  const anchor = document.createElement("a");
  anchor.href = url;
  anchor.download = filename;
  document.body.appendChild(anchor);
  anchor.click();
  anchor.remove();
  URL.revokeObjectURL(url);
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
