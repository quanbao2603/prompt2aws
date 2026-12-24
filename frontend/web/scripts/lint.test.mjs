import { execFileSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { describe, expect, it } from "vitest";

import { lintSourceText } from "./lint.mjs";

describe("AST frontend linter (scripts/lint.mjs)", () => {
  it("catches forbidden browser storage, unsafe DOM, duplicated Rust rules, raw fetch, and React/API hygiene violations", () => {
    expect(lintSourceText("src/hooks/badStorage.ts", "localStorage.setItem('k', 'v');").map((v) => v.rule)).toContain(
      "security/no-browser-storage"
    );
    expect(lintSourceText("src/hooks/badSession.ts", "window.sessionStorage.getItem('k');").map((v) => v.rule)).toContain(
      "security/no-browser-storage"
    );
    expect(lintSourceText("src/hooks/badCookie.ts", "const c = document.cookie;").map((v) => v.rule)).toContain(
      "security/no-browser-storage"
    );
    expect(lintSourceText("src/hooks/badIdb.ts", "indexedDB.open('db');").map((v) => v.rule)).toContain(
      "security/no-browser-storage"
    );
    expect(
      lintSourceText("src/components/BadDom.tsx", "export const X = () => <div dangerouslySetInnerHTML={{ __html: 'x' }} />;").map(
        (v) => v.rule
      )
    ).toContain("security/no-unsafe-dom");
    expect(lintSourceText("src/hooks/badDom2.ts", "el.innerHTML = 'x'; eval('1'); new Function('return 1'); document.write('hi');").length).toBe(
      4
    );
    expect(
      lintSourceText("src/canvas/dup.ts", "export const CONTAINER_ALLOWED_PARENTS = {}; export function planVisualHierarchySync() {} export function collectUnpinnedLayoutAnchors() {}").map(
        (v) => v.rule
      )
    ).toEqual([
      "architecture/no-duplicated-rust-rules",
      "architecture/no-duplicated-rust-rules",
      "architecture/no-duplicated-rust-rules"
    ]);
    expect(lintSourceText("src/hooks/badFetch.ts", "void fetch('/api/v1/health');").map((v) => v.rule)).toContain(
      "architecture/no-raw-fetch"
    );
    expect(lintSourceText("src/hooks/badLog.ts", "console.log('debug');").map((v) => v.rule)).toContain(
      "hygiene/no-console-log"
    );
    expect(lintSourceText("src/api/badDto.ts", "export const f = (dto: { x?: string }) => dto.x!;").map((v) => v.rule)).toContain(
      "boundary/no-non-null-assertion-in-api"
    );
    expect(
      lintSourceText(
        "src/components/BadEffect.tsx",
        "import { useEffect } from 'react'; export function Bad({ id }: { id: string }) { useEffect(() => { void id; }); return <div />; }"
      ).map((v) => v.rule)
    ).toContain("react/use-effect-deps");
    expect(
      lintSourceText(
        "src/components/BadRenderSet.tsx",
        "import { useState } from 'react'; export function Bad() { const [n, setN] = useState(0); setN(1); return <div>{n}</div>; }"
      ).map((v) => v.rule)
    ).toContain("react/no-render-set-state");
  });

  it("allows valid transport fetch, safe React patterns, and exits non-zero on synthetic violations via CLI", () => {
    expect(lintSourceText("src/api/httpTransport.ts", "export const ok = () => fetch('/api/v1/health');")).toEqual([]);
    expect(
      lintSourceText(
        "src/components/Good.tsx",
        "import { useEffect, useState } from 'react'; export function Good({ id }: { id: string }) { const [n, setN] = useState(0); useEffect(() => { setN(1); void id; }, [id]); return <button onClick={() => setN(n + 1)}>{n}</button>; }"
      )
    ).toEqual([]);

    const tmpDir = fs.mkdtempSync(path.join(os.tmpdir(), "p2a-lint-test-"));
    try {
      const badSrc = path.join(tmpDir, "src");
      fs.mkdirSync(badSrc, { recursive: true });
      fs.writeFileSync(path.join(badSrc, "bad.ts"), "localStorage.setItem('tok', 'secret');\n", "utf8");
      const lintScript = path.resolve(process.cwd(), "scripts", "lint.mjs");
      let exitCode = 0;
      try {
        execFileSync(process.execPath, [lintScript, badSrc], { stdio: "pipe" });
      } catch (err) {
        exitCode = err.status ?? 1;
      }
      expect(exitCode).toBe(1);
    } finally {
      fs.rmSync(tmpDir, { recursive: true, force: true });
    }
  });

  it("enforces Gate 8 SSE dispose, isHttpCapable, client revision increment, registry types, and cbRef rules", () => {
    expect(
      lintSourceText(
        "src/api/sseClient.ts",
        "export function stop(transport: { dispose?: () => void }) { transport.dispose?.(); }"
      ).map((v) => v.rule)
    ).toContain("architecture/no-sse-transport-dispose");

    expect(
      lintSourceText(
        "src/api/helper.ts",
        "export function isHttpCapable(x: unknown) { return Boolean(x); }"
      ).map((v) => v.rule)
    ).toContain("architecture/no-duck-type-http-capable");
    expect(
      lintSourceText(
        "src/api/sseClient.test.ts",
        "expect(typeof isHttpCapable).toBe('undefined');"
      ).map((v) => v.rule)
    ).toContain("architecture/no-duck-type-http-capable");

    expect(
      lintSourceText(
        "src/hooks/documentMutationActions.ts",
        "export const next = (doc: { document_revision: number }) => ({ ...doc, document_revision: doc.document_revision + 1 });"
      ).map((v) => v.rule)
    ).toContain("architecture/no-client-revision-increment");
    expect(
      lintSourceText(
        "src/hooks/documentMutationActions.ts",
        "export const next = (expectedRev: number) => ({ document_revision: expectedRev + 1 });"
      ).map((v) => v.rule)
    ).toContain("architecture/no-client-revision-increment");
    expect(
      lintSourceText(
        "src/hooks/documentMutationActions.ts",
        "export const ok = (saved: { document: { document_revision: number } }) => ({ document_revision: saved.document.document_revision });"
      )
    ).toEqual([]);

    expect(
      lintSourceText(
        "src/api/types/document.ts",
        "export type WorkbenchTab = 'canvas' | 'findings'; export type ExportFormat = 'svg' | 'png';"
      ).map((v) => v.rule)
    ).toEqual([
      "architecture/no-duplicate-registry-types",
      "architecture/no-duplicate-registry-types"
    ]);
    expect(
      lintSourceText(
        "src/api/types/document.ts",
        "import type { WorkbenchTab } from './other'; export type { WorkbenchTab };"
      ).map((v) => v.rule)
    ).toContain("architecture/no-duplicate-registry-types");
    expect(
      lintSourceText(
        "src/api/types/document.ts",
        "import type { WorkbenchTab } from '../../components/workbench/tabRegistry'; import type { ExportFormat } from '../exportFormatRegistry'; export type { ExportFormat, WorkbenchTab };"
      )
    ).toEqual([]);
    expect(
      lintSourceText(
        "src/components/workbench/tabRegistry.tsx",
        "export type WorkbenchTab = 'canvas';"
      )
    ).toEqual([]);
    expect(
      lintSourceText(
        "src/api/exportFormatRegistry.ts",
        "export type ExportFormat = 'svg';"
      )
    ).toEqual([]);

    expect(
      lintSourceText(
        "src/hooks/useWorkbenchState.ts",
        "import { useRef } from 'react'; export function useWorkbenchState() { const cbRef = useRef(null); return cbRef; }"
      ).map((v) => v.rule)
    ).toContain("architecture/no-workbench-cbref");
  });
});
