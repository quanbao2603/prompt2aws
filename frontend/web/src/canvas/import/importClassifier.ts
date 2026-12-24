import { ALLOWED_IMPORT_EXTS, MAX_IMPORT_BYTES } from "../../api/limits";

export { ALLOWED_IMPORT_EXTS, MAX_IMPORT_BYTES };

export type ImportFileKind =
  | "p2a_canonical"
  | "terraform"
  | "terraform_json"
  | "cloudformation"
  | "drawio"
  | "mermaid"
  | "ambiguous"
  | "unsupported";

export interface ImportClassification {
  kind: ImportFileKind;
  canonicalFormat?: "yaml" | "json";
  candidates?: string[];
  reason?: string;
}

const isRecord = (v: unknown): v is Record<string, unknown> =>
  typeof v === "object" && v !== null && !Array.isArray(v);

function tryParseJsonObject(text: string): Record<string, unknown> | null {
  if (!text.trimStart().startsWith("{")) return null;
  try {
    const parsed: unknown = JSON.parse(text);
    return isRecord(parsed) ? parsed : null;
  } catch {
    return null;
  }
}

function isP2aJson(obj: Record<string, unknown>): boolean {
  if (!("schema_revision" in obj || "schema_version" in obj)) return false;
  return (
    Array.isArray(obj.pages) ||
    (isRecord(obj.meta) && typeof obj.meta.id === "string") ||
    isRecord(obj.topology)
  );
}

function isP2aYaml(content: string): boolean {
  if (!/^\s*(?:schema_revision|schema_version)\s*:/m.test(content)) return false;
  return (
    /^\s*(?:pages|topology)\s*:/m.test(content) ||
    (/^\s*meta\s*:/m.test(content) && /^\s+id\s*:/m.test(content))
  );
}

export function classifyImportFile(filename: string, content: string): ImportClassification {
  if (new TextEncoder().encode(content).length > MAX_IMPORT_BYTES) {
    return { kind: "unsupported", reason: `Import file "${filename}" exceeds the 2 MiB size limit.` };
  }
  if (!content.trim()) {
    return { kind: "unsupported", reason: `Import file "${filename}" is empty.` };
  }

  const lower = filename.toLowerCase();
  const jsonObj = tryParseJsonObject(content);

  // 1. Canonical p2a-schema JSON/YAML first.
  if (jsonObj && isP2aJson(jsonObj)) return { kind: "p2a_canonical", canonicalFormat: "json" };
  if (!jsonObj && isP2aYaml(content)) return { kind: "p2a_canonical", canonicalFormat: "yaml" };

  // 2. Terraform HCL (.tf / .hcl).
  if (lower.endsWith(".tf") || lower.endsWith(".hcl")) return { kind: "terraform" };

  // 3. Terraform JSON (.tf.json or JSON with Terraform plan/state/config markers).
  if (
    lower.endsWith(".tf.json") ||
    (jsonObj &&
      ("terraform_version" in jsonObj ||
        "planned_values" in jsonObj ||
        isRecord(jsonObj.terraform) ||
        (isRecord(jsonObj.resource) && Object.keys(jsonObj.resource).some((k) => k.startsWith("aws_")))))
  ) {
    return { kind: "terraform_json" };
  }

  // 4. CloudFormation JSON/YAML.
  if (
    (jsonObj && ("AWSTemplateFormatVersion" in jsonObj || isRecord(jsonObj.Resources))) ||
    (!jsonObj &&
      (/^\s*AWSTemplateFormatVersion\s*:/m.test(content) ||
        (/^\s*Resources\s*:/m.test(content) &&
          (/\bAWS::[A-Za-z0-9_]+::[A-Za-z0-9_]+/.test(content) || /^\s*Resources\s*:\s*(?:#.*)?$/m.test(content)))))
  ) {
    return { kind: "cloudformation" };
  }

  // 5. Draw.io XML.
  if (lower.endsWith(".drawio") || lower.endsWith(".xml") || /<\s*(?:mxfile|mxGraphModel)\b/i.test(content)) {
    return { kind: "drawio" };
  }

  // 5b. Mermaid flowchart / graph / sequenceDiagram.
  if (lower.endsWith(".mmd") || lower.endsWith(".mermaid")) {
    return { kind: "mermaid" };
  }
  if (!jsonObj && !/<\s*(?:mxfile|mxGraphModel)\b/i.test(content)) {
    const firstMeaningful = content
      .split(/\r?\n/)
      .map((l) => l.trim())
      .find((l) => l.length > 0 && !l.startsWith("%%"));
    if (firstMeaningful && /^(?:flowchart|graph\b|sequenceDiagram\b)/i.test(firstMeaningful)) {
      return { kind: "mermaid" };
    }
  }

  // 6. Ambiguous YAML/JSON/template — prompt user instead of guessing.
  if (lower.endsWith(".json")) {
    return {
      kind: "ambiguous",
      candidates: ["terraform_json", "cloudformation", "p2a_canonical"],
      reason: "JSON file has no clear Terraform, CloudFormation, or p2a-schema header."
    };
  }
  if (lower.endsWith(".yaml") || lower.endsWith(".yml") || lower.endsWith(".template")) {
    return {
      kind: "ambiguous",
      candidates: ["cloudformation", "p2a_canonical"],
      reason: "YAML/template file has no clear CloudFormation or p2a-schema header."
    };
  }

  return {
    kind: "unsupported",
    reason: `Unsupported file format "${filename}". Supported: .p2a.yaml, .p2a.json, .drawio, .mmd, .tf, .tf.json, .hcl, .template.`
  };
}
