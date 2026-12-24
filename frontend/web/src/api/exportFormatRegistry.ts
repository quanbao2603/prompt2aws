export interface ExportMenuVariant {
  readonly label: string;
  readonly scale?: number;
  readonly filenameExt?: string;
}

export interface ExportFormatDescriptor {
  readonly id: string;
  readonly label: string;
  readonly ext: string;
  readonly mimeType: string;
  readonly isBinary: boolean;
  readonly supportsTheme: boolean;
  readonly endpoint: "/export" | "/export-bundle";
  readonly downloadMode: "artifact" | "bundle";
  readonly menuGroup: "current_page" | "project";
  readonly menuVariants: readonly ExportMenuVariant[];
  readonly supportsCopy?: boolean;
  readonly copyLabel?: string;
  readonly copyScale?: number;
  readonly inCommandPalette?: boolean;
  readonly bundleFilenameSuffix?: string;
}

export const EXPORT_FORMAT_REGISTRY = [
  {
    id: "svg",
    label: "SVG",
    ext: "svg",
    mimeType: "image/svg+xml",
    isBinary: false,
    supportsTheme: true,
    endpoint: "/export",
    downloadMode: "artifact",
    menuGroup: "current_page",
    menuVariants: [{ label: "Download SVG" }],
    supportsCopy: true,
    copyLabel: "Copy SVG",
    copyScale: 1.0,
    inCommandPalette: true
  },
  {
    id: "png",
    label: "PNG",
    ext: "png",
    mimeType: "image/png",
    isBinary: true,
    supportsTheme: true,
    endpoint: "/export",
    downloadMode: "artifact",
    menuGroup: "current_page",
    menuVariants: [
      { label: "Download PNG (1x)", scale: 1.0 },
      { label: "Download PNG (2x HD)", scale: 2.0 }
    ],
    supportsCopy: true,
    copyLabel: "Copy PNG (2x)",
    copyScale: 2.0,
    inCommandPalette: true
  },
  {
    id: "pdf",
    label: "PDF",
    ext: "pdf",
    mimeType: "application/pdf",
    isBinary: true,
    supportsTheme: true,
    endpoint: "/export",
    downloadMode: "artifact",
    menuGroup: "current_page",
    menuVariants: [{ label: "Download PDF (.pdf)", scale: 2.0 }],
    inCommandPalette: true
  },
  {
    id: "drawio",
    label: "Draw.io",
    ext: "drawio",
    mimeType: "application/xml",
    isBinary: false,
    supportsTheme: false,
    endpoint: "/export",
    downloadMode: "artifact",
    menuGroup: "current_page",
    menuVariants: [
      { label: "Download Draw.io (.drawio)" },
      { label: "Download Draw.io XML (.drawio.xml)", filenameExt: "drawio.xml" }
    ],
    inCommandPalette: true
  },
  {
    id: "mermaid",
    label: "Mermaid",
    ext: "mmd",
    mimeType: "text/plain;charset=utf-8",
    isBinary: false,
    supportsTheme: false,
    endpoint: "/export",
    downloadMode: "artifact",
    menuGroup: "current_page",
    menuVariants: [{ label: "Download Mermaid (.mmd)" }],
    supportsCopy: true,
    copyLabel: "Copy Mermaid",
    copyScale: 1.0
  },
  {
    id: "yaml",
    label: "Canonical YAML",
    ext: "p2a.yaml",
    mimeType: "application/yaml",
    isBinary: false,
    supportsTheme: false,
    endpoint: "/export",
    downloadMode: "artifact",
    menuGroup: "project",
    menuVariants: [{ label: "Canonical YAML (.p2a.yaml)" }]
  },
  {
    id: "json",
    label: "Canonical JSON",
    ext: "p2a.json",
    mimeType: "application/json",
    isBinary: false,
    supportsTheme: false,
    endpoint: "/export",
    downloadMode: "artifact",
    menuGroup: "project",
    menuVariants: [{ label: "Canonical JSON (.p2a.json)" }]
  },
  {
    id: "drawio_multipage",
    label: "Draw.io (All Pages)",
    ext: "drawio",
    mimeType: "application/xml",
    isBinary: false,
    supportsTheme: false,
    endpoint: "/export",
    downloadMode: "artifact",
    menuGroup: "project",
    menuVariants: [
      { label: "Draw.io (All Pages)" },
      { label: "Draw.io XML (All Pages)", filenameExt: "drawio.xml" }
    ]
  },
  {
    id: "pdf_multipage",
    label: "PDF (All Pages)",
    ext: "pdf",
    mimeType: "application/pdf",
    isBinary: true,
    supportsTheme: true,
    endpoint: "/export",
    downloadMode: "artifact",
    menuGroup: "project",
    menuVariants: [{ label: "PDF (All Pages)", scale: 2.0 }]
  },
  {
    id: "svg_zip",
    label: "SVG Bundle (ZIP)",
    ext: "zip",
    mimeType: "application/zip",
    isBinary: true,
    supportsTheme: true,
    endpoint: "/export-bundle",
    downloadMode: "bundle",
    menuGroup: "project",
    menuVariants: [{ label: "SVG Bundle (ZIP)" }],
    bundleFilenameSuffix: "svg-bundle.zip"
  },
  {
    id: "png_zip",
    label: "PNG Bundle (ZIP)",
    ext: "zip",
    mimeType: "application/zip",
    isBinary: true,
    supportsTheme: true,
    endpoint: "/export-bundle",
    downloadMode: "bundle",
    menuGroup: "project",
    menuVariants: [{ label: "PNG Bundle (ZIP)", scale: 2.0 }],
    bundleFilenameSuffix: "png-bundle.zip"
  }
] as const satisfies readonly ExportFormatDescriptor[];

export type AnyExportFormat = (typeof EXPORT_FORMAT_REGISTRY)[number]["id"];
export type ExportFormat = Extract<
  (typeof EXPORT_FORMAT_REGISTRY)[number],
  { downloadMode: "artifact" }
>["id"];
export type ExportBundleFormat = Extract<
  (typeof EXPORT_FORMAT_REGISTRY)[number],
  { downloadMode: "bundle" }
>["id"];
export type CopyableExportFormat = Extract<
  (typeof EXPORT_FORMAT_REGISTRY)[number],
  { supportsCopy: true }
>["id"];

export const DEFAULT_BUNDLE_FORMAT: ExportBundleFormat = "svg_zip";

export function getExportFormatEntry(format: string): ExportFormatDescriptor | undefined {
  const key = format.toLowerCase();
  return EXPORT_FORMAT_REGISTRY.find((entry) => entry.id === key);
}
