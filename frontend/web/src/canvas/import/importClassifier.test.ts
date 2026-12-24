import { describe, expect, it } from "vitest";

import { classifyImportFile, MAX_IMPORT_BYTES } from "./importClassifier";

describe("classifyImportFile (WLP-4)", () => {
  it("prioritizes canonical p2a-schema YAML and JSON", () => {
    const p2aYamlRevision = [
      "schema_revision: 1",
      "meta:",
      "  id: doc_1",
      "pages:",
      "  - id: page_main"
    ].join("\n");
    expect(classifyImportFile("arch.p2a.yaml", p2aYamlRevision)).toEqual({
      kind: "p2a_canonical",
      canonicalFormat: "yaml"
    });

    const p2aYamlVersion = [
      "schema_version: 1",
      "meta:",
      "  id: doc_2",
      "pages:",
      "  - id: page_main"
    ].join("\n");
    expect(classifyImportFile("arch.yaml", p2aYamlVersion)).toEqual({
      kind: "p2a_canonical",
      canonicalFormat: "yaml"
    });

    const p2aJson = JSON.stringify({
      schema_revision: 2,
      meta: { id: "doc_json" },
      pages: []
    });
    expect(classifyImportFile("arch.json", p2aJson)).toEqual({
      kind: "p2a_canonical",
      canonicalFormat: "json"
    });
  });

  it("classifies .tf / .hcl as terraform and .tf.json / planned_values as terraform_json", () => {
    expect(classifyImportFile("main.tf", 'resource "aws_vpc" "main" {}')).toEqual({
      kind: "terraform"
    });
    expect(classifyImportFile("infra.hcl", 'resource "aws_s3_bucket" "b" {}')).toEqual({
      kind: "terraform"
    });

    expect(classifyImportFile("infra.tf.json", '{"resource":{}}')).toEqual({
      kind: "terraform_json"
    });

    const planJson = JSON.stringify({
      format_version: "1.2",
      terraform_version: "1.9.0",
      planned_values: { root_module: { resources: [] } }
    });
    expect(classifyImportFile("plan.json", planJson)).toEqual({
      kind: "terraform_json"
    });
  });

  it("distinguishes CloudFormation YAML/JSON from canonical p2a YAML", () => {
    const cfnYaml = [
      "AWSTemplateFormatVersion: '2010-09-09'",
      "Resources:",
      "  MyBucket:",
      "    Type: AWS::S3::Bucket"
    ].join("\n");
    expect(classifyImportFile("stack.yaml", cfnYaml)).toEqual({
      kind: "cloudformation"
    });

    const cfnJson = JSON.stringify({
      AWSTemplateFormatVersion: "2010-09-09",
      Resources: { MyVpc: { Type: "AWS::EC2::VPC" } }
    });
    expect(classifyImportFile("template.json", cfnJson)).toEqual({
      kind: "cloudformation"
    });
  });

  it("classifies .drawio / XML mxfile as drawio", () => {
    expect(classifyImportFile("diagram.drawio", "<mxfile><diagram/></mxfile>")).toEqual({
      kind: "drawio"
    });
    expect(classifyImportFile("export.xml", "<mxGraphModel></mxGraphModel>")).toEqual({
      kind: "drawio"
    });
  });

  it("classifies .mmd / .mermaid and flowchart/sequenceDiagram text as mermaid", () => {
    expect(classifyImportFile("arch.mmd", "flowchart LR\nA-->B")).toEqual({ kind: "mermaid" });
    expect(classifyImportFile("seq.mermaid", "sequenceDiagram\nA->>B: hi")).toEqual({ kind: "mermaid" });
    expect(classifyImportFile("pasted.txt", "flowchart TD\n  S3[Amazon S3] --> LMB[AWS Lambda]")).toEqual({ kind: "mermaid" });
    expect(classifyImportFile("pasted.txt", "graph LR\n  A-->B")).toEqual({ kind: "mermaid" });
  });

  it("returns ambiguous with candidates for generic .json/.yaml so UI prompts user", () => {
    const res = classifyImportFile("unknown.json", JSON.stringify({ hello: "world" }));
    expect(res.kind).toBe("ambiguous");
    expect(res.candidates).toEqual(["terraform_json", "cloudformation", "p2a_canonical"]);

    const yamlRes = classifyImportFile("ambiguous.yaml", "name: custom\nitems:\n  - a\n");
    expect(yamlRes.kind).toBe("ambiguous");
    expect(yamlRes.candidates).toEqual(["cloudformation", "p2a_canonical"]);
  });

  it("rejects files over 2 MiB and unsupported extensions", () => {
    const oversized = "a".repeat(MAX_IMPORT_BYTES + 1);
    expect(classifyImportFile("huge.tf", oversized).kind).toBe("unsupported");
    // Multi-byte UTF-8 file < 2M JS chars but > 2 MiB UTF-8 bytes must also be rejected.
    const multiByteOversized = "🚀".repeat(Math.floor(MAX_IMPORT_BYTES / 4) + 1);
    expect(multiByteOversized.length).toBeLessThan(MAX_IMPORT_BYTES);
    expect(classifyImportFile("emoji.tf", multiByteOversized).kind).toBe("unsupported");
    // Exact 2 MiB boundary is accepted.
    const exactLimit = 'resource "aws_vpc" "v" {}\n'.padEnd(MAX_IMPORT_BYTES, " ");
    expect(new TextEncoder().encode(exactLimit).length).toBe(MAX_IMPORT_BYTES);
    expect(classifyImportFile("exact.tf", exactLimit).kind).toBe("terraform");
    expect(classifyImportFile("notes.txt", "hello").kind).toBe("unsupported");
  });
});
