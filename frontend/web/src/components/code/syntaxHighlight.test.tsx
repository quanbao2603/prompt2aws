import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { useState } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";

import { IdeCodeEditor, IdeCodeView } from "./IdeCodeView";
import { highlightCode, inferCodeLanguage } from "./syntaxHighlight";

afterEach(() => {
  cleanup();
});

describe("syntaxHighlight & IDE code components", () => {
  it("infers language from hint, filename, and content fallback", () => {
    expect(inferCodeLanguage("tfjson")).toBe("json");
    expect(inferCodeLanguage(undefined, "plan.tf.json")).toBe("json");
    expect(inferCodeLanguage("terraform")).toBe("hcl");
    expect(inferCodeLanguage(undefined, "infra/main.tf")).toBe("hcl");
    expect(inferCodeLanguage("cloudformation")).toBe("yaml");
    expect(inferCodeLanguage(undefined, "template.yaml")).toBe("yaml");
    expect(inferCodeLanguage("cdk", "lib/stack.ts")).toBe("ts");
    expect(inferCodeLanguage(undefined, "unknown.txt", 'resource "aws_s3_bucket" "b" {}')).toBe("hcl");
    expect(inferCodeLanguage(undefined, "unknown.txt", '{"a": 1}')).toBe("json");
    expect(inferCodeLanguage(undefined, "unknown.txt", "AWSTemplateFormatVersion: '2010-09-09'")).toBe("yaml");
  });

  it("highlights HCL with keywords, blocks, properties, interpolation, refs, rainbow braces, indent guides, comments, and diffs", () => {
    const hcl = [
      'terraform {',
      '  required_providers {',
      '    aws = {',
      '      source  = "hashicorp/aws"',
      '      version = "~> 5.0"',
      '    }',
      '  }',
      '}',
      'locals {',
      '  name_prefix = "${var.project}-${var.environment}"',
      '  # line comment',
      '  /* block',
      '     comment */',
      '  enabled = false',
      '}',
      '+ resource "aws_s3_bucket" "new" {',
      '- resource "aws_s3_bucket" "old" {'
    ].join("\n");

    const lines = highlightCode(hcl, "hcl");
    expect(lines).toHaveLength(17);
    expect(lines[0].tokens.some(([k, t]) => k === "kw" && t === "terraform")).toBe(true);
    expect(lines[1].tokens.some(([k, t]) => k === "blk" && t === "required_providers")).toBe(true);
    expect(lines[3].tokens.some(([k, t]) => k === "prop" && t === "source")).toBe(true);
    expect(lines[3].tokens.some(([k, t]) => k === "str" && t.includes("hashicorp/aws"))).toBe(true);
    const interp = lines[9].tokens;
    expect(interp.some(([k, t]) => k === "blk" && t === "${")).toBe(true);
    expect(interp.some(([k, t]) => k === "ref" && t === "var")).toBe(true);
    expect(interp.some(([k, t]) => k === "prop" && t === "project")).toBe(true);
    expect(lines[10].tokens.some(([k]) => k === "cmt")).toBe(true);
    expect(lines[11].tokens.some(([k]) => k === "cmt")).toBe(true);
    expect(lines[12].tokens.some(([k]) => k === "cmt")).toBe(true);
    expect(lines[13].tokens.some(([k, t]) => k === "ref" && t === "false")).toBe(true);
    expect(lines[0].tokens.some(([k]) => k === "b0")).toBe(true);
    expect(lines[1].tokens.some(([k]) => k === "b1")).toBe(true);
    expect(lines[2].tokens.some(([k]) => k === "b2")).toBe(true);
    expect(lines[15].diff).toBe("add");
    expect(lines[15].tokens[0]).toEqual(["add", "+"]);
    expect(lines[16].diff).toBe("del");
    expect(lines[16].tokens[0]).toEqual(["del", "-"]);
  });

  it("highlights CloudFormation YAML, JSON, and TypeScript", () => {
    const yaml = highlightCode(
      [
        "AWSTemplateFormatVersion: '2010-09-09'",
        "Resources:",
        "  Vpc:",
        "    Type: AWS::EC2::VPC",
        "    Properties:",
        "      CidrBlock: !Ref VpcCidr"
      ].join("\n"),
      "yaml"
    );
    expect(yaml[0].tokens.some(([k, t]) => k === "kw" && t === "AWSTemplateFormatVersion")).toBe(true);
    expect(yaml[3].tokens.some(([k, t]) => k === "blk" && t === "AWS::EC2::VPC")).toBe(true);
    expect(yaml[5].tokens.some(([k, t]) => k === "ref" && t === "!Ref")).toBe(true);

    const json = highlightCode('{\n  "enabled": true,\n  "count": 42,\n  "note": "ok"\n}', "json");
    expect(json[1].tokens.some(([k, t]) => k === "prop" && t === '"enabled"')).toBe(true);
    expect(json[1].tokens.some(([k, t]) => k === "ref" && t === "true")).toBe(true);
    expect(json[2].tokens.some(([k, t]) => k === "num" && t === "42")).toBe(true);
    expect(json[3].tokens.some(([k, t]) => k === "str" && t === '"ok"')).toBe(true);

    const ts = highlightCode(
      ['import * as cdk from "aws-cdk-lib";', "export class Stack extends cdk.Stack {", "  // hi", "}"].join("\n"),
      "ts"
    );
    expect(ts[0].tokens.some(([k, t]) => k === "kw" && t === "import")).toBe(true);
    expect(ts[1].tokens.some(([k, t]) => k === "kw" && t === "class")).toBe(true);
    expect(ts[1].tokens.some(([k, t]) => k === "blk" && t === "Stack")).toBe(true);
    expect(ts[2].tokens.some(([k]) => k === "cmt")).toBe(true);
  });

  it("renders IdeCodeView with clean copyable pre content and spans without innerHTML", () => {
    const { container } = render(
      <IdeCodeView code={'resource "aws_s3_bucket" "b" {}\n'} language="hcl" showLineNumbers />
    );
    const pre = container.querySelector("pre");
    expect(pre?.textContent).toBe('resource "aws_s3_bucket" "b" {}');
    expect(pre?.textContent).not.toContain("1");
    expect(container.querySelector(".p2a-syn-kw")?.textContent).toBe("resource");
    expect(container.querySelectorAll(".p2a-ide-ln").length).toBe(1);
  });

  it("renders IdeCodeEditor preserving textarea interactions, readOnly, and highlighted underlay", () => {
    const onChange = vi.fn();
    const { rerender } = render(
      <IdeCodeEditor
        ariaLabel="Test Editor"
        value={'provider "aws" {\n  region = "us-east-1"\n}'}
        onChange={onChange}
        language="hcl"
      />
    );
    const ta = screen.getByLabelText("Test Editor") as HTMLTextAreaElement;
    expect(ta.value).toContain('provider "aws"');
    fireEvent.change(ta, { target: { value: 'provider "aws" {\n  region = "us-west-2"\n}' } });
    expect(onChange).toHaveBeenCalledWith('provider "aws" {\n  region = "us-west-2"\n}');

    rerender(
      <IdeCodeEditor
        ariaLabel="Test Editor"
        readOnly
        value={'provider "aws" {\n  region = "us-west-2"\n}'}
        language="hcl"
      />
    );
    expect((screen.getByLabelText("Test Editor") as HTMLTextAreaElement).readOnly).toBe(true);
    expect(document.querySelectorAll(".p2a-ide-ln").length).toBe(3);
  });

  it("supports IDE Tab indent/outdent, smart Enter, auto-closing quotes, skip-over, Backspace pair, and readOnly guard", () => {
    const Harness = () => {
      const [val, setVal] = useState('resource "aws_s3_bucket" "app_data" {\n  bucket = "prod-app-data"\n\n}');
      return <IdeCodeEditor ariaLabel="IDE Key Test" value={val} onChange={setVal} language="hcl" />;
    };
    render(<Harness />);
    const ta = screen.getByLabelText("IDE Key Test") as HTMLTextAreaElement;
    const line3Pos = ta.value.indexOf("\n\n") + 1;

    // Tab at col 0 of line 3 indents 2 spaces (aligning under `bucket`) and keeps focus in editor
    ta.setSelectionRange(line3Pos, line3Pos);
    const tabAllowed = fireEvent.keyDown(ta, { key: "Tab" });
    expect(tabAllowed).toBe(false);
    expect(ta.value.split("\n")[2]).toBe("  ");
    expect(ta.selectionStart).toBe(line3Pos + 2);

    // Shift+Tab outdents back to col 0
    fireEvent.keyDown(ta, { key: "Tab", shiftKey: true });
    expect(ta.value.split("\n")[2]).toBe("");

    // Auto-closing quote, skip-over closing quote, and Backspace pair removal
    fireEvent.keyDown(ta, { key: '"' });
    expect(ta.value.split("\n")[2]).toBe('""');
    expect(ta.selectionStart).toBe(line3Pos + 1);
    fireEvent.keyDown(ta, { key: '"' });
    expect(ta.selectionStart).toBe(line3Pos + 2);
    expect(ta.value.split("\n")[2]).toBe('""');
    ta.setSelectionRange(line3Pos + 1, line3Pos + 1);
    fireEvent.keyDown(ta, { key: "Backspace" });
    expect(ta.value.split("\n")[2]).toBe("");

    // Smart Enter inside empty `{}` expands into 3 properly indented lines
    const emptyBraces = ta.value.indexOf("\n\n}") + 1;
    ta.setSelectionRange(emptyBraces, emptyBraces);
    fireEvent.keyDown(ta, { key: "{" });
    expect(ta.value.slice(emptyBraces, emptyBraces + 3)).toBe("{}\n");
    fireEvent.keyDown(ta, { key: "Enter" });
    expect(ta.value.slice(emptyBraces, emptyBraces + 6)).toBe("{\n  \n}");

    // Smart Enter after opening brace with body below indents next line by 2 spaces
    const bracePos = ta.value.indexOf("{");
    ta.setSelectionRange(bracePos + 1, bracePos + 1);
    fireEvent.keyDown(ta, { key: "Enter" });
    expect(ta.value.slice(bracePos, bracePos + 5)).toBe("{\n  \n");

    // Smart Enter at end of indented attribute preserves indentation
    const attrEnd = ta.value.indexOf('prod-app-data"') + 'prod-app-data"'.length;
    ta.setSelectionRange(attrEnd, attrEnd);
    fireEvent.keyDown(ta, { key: "Enter" });
    expect(ta.value.split("\n")[3]).toBe("  ");

    // readOnly prevents Tab interception
    cleanup();
    render(<IdeCodeEditor ariaLabel="IDE ReadOnly" readOnly value="abc" language="hcl" />);
    const ro = screen.getByLabelText("IDE ReadOnly") as HTMLTextAreaElement;
    expect(fireEvent.keyDown(ro, { key: "Tab" })).toBe(true);
    expect(ro.value).toBe("abc");
  });
});
