import React, { useMemo } from "react";

import { IdeCodeView } from "../../code/IdeCodeView";

export interface DiffStats {
  diffText: string;
  added: number;
  removed: number;
  unchanged: number;
  isNewFile: boolean;
}

const MAX_LCS_CELLS = 300_000;

/**
 * Compact LCS line diff between `before` (Rust baseline) and `after` (AI enhanced).
 * Trims common prefix/suffix first and bounds LCS matrix work so large files never stall UI.
 */
export function buildUnifiedFileDiff(before: string | undefined, after: string): DiffStats {
  const a = (before ?? "").replace(/\r\n/g, "\n").replace(/\n$/, "").split("\n");
  const b = after.replace(/\r\n/g, "\n").replace(/\n$/, "").split("\n");
  const aClean = before === undefined ? [] : a;
  const bClean = after.length === 0 ? [] : b;

  if (before === undefined) {
    return {
      diffText: bClean.map((l) => `+${l}`).join("\n"),
      added: bClean.length,
      removed: 0,
      unchanged: 0,
      isNewFile: true
    };
  }

  let pre = 0;
  while (pre < aClean.length && pre < bClean.length && aClean[pre] === bClean[pre]) pre += 1;
  let suf = 0;
  while (
    suf < aClean.length - pre &&
    suf < bClean.length - pre &&
    aClean[aClean.length - 1 - suf] === bClean[bClean.length - 1 - suf]
  ) {
    suf += 1;
  }

  const midA = aClean.slice(pre, aClean.length - suf);
  const midB = bClean.slice(pre, bClean.length - suf);
  const out: string[] = [];
  for (let i = 0; i < pre; i += 1) out.push(` ${aClean[i]}`);

  let added = midB.length;
  let removed = midA.length;
  let unchanged = pre + suf;

  if (midA.length === 0 && midB.length === 0) {
    // identical
  } else if (midA.length * midB.length > MAX_LCS_CELLS) {
    for (const l of midA) out.push(`-${l}`);
    for (const l of midB) out.push(`+${l}`);
  } else {
    const n = midA.length;
    const m = midB.length;
    const dp: Uint32Array[] = Array.from({ length: n + 1 }, () => new Uint32Array(m + 1));
    for (let i = n - 1; i >= 0; i -= 1) {
      for (let j = m - 1; j >= 0; j -= 1) {
        dp[i][j] =
          midA[i] === midB[j]
            ? dp[i + 1][j + 1] + 1
            : Math.max(dp[i + 1][j], dp[i][j + 1]);
      }
    }
    added = 0;
    removed = 0;
    unchanged = pre + suf;
    let i = 0;
    let j = 0;
    while (i < n && j < m) {
      if (midA[i] === midB[j]) {
        out.push(` ${midA[i]}`);
        unchanged += 1;
        i += 1;
        j += 1;
      } else if (dp[i + 1][j] >= dp[i][j + 1]) {
        out.push(`-${midA[i]}`);
        removed += 1;
        i += 1;
      } else {
        out.push(`+${midB[j]}`);
        added += 1;
        j += 1;
      }
    }
    while (i < n) {
      out.push(`-${midA[i]}`);
      removed += 1;
      i += 1;
    }
    while (j < m) {
      out.push(`+${midB[j]}`);
      added += 1;
      j += 1;
    }
  }

  for (let i = aClean.length - suf; i < aClean.length; i += 1) out.push(` ${aClean[i]}`);

  return {
    diffText: out.join("\n"),
    added,
    removed,
    unchanged,
    isNewFile: false
  };
}

export interface TerraformDiffViewProps {
  before?: string;
  after: string;
  fileName: string;
}

export const TerraformDiffView: React.FC<TerraformDiffViewProps> = ({
  before,
  after,
  fileName
}) => {
  const diff = useMemo(() => buildUnifiedFileDiff(before, after), [before, after]);

  return (
    <div
      className="flex min-h-0 flex-1 flex-col overflow-hidden rounded-b-lg border border-t-0 p2a-bdr"
      data-testid="terraform-diff-view"
    >
      <div className="flex flex-wrap items-center justify-between gap-2 border-b p2a-bdr p2a-bg-s px-3 py-1.5 p2a-xs">
        <span className="font-mono p2a-sub">
          Diff: <strong className="p2a-txt">{fileName}</strong>
        </span>
        <div className="flex items-center gap-2 font-mono">
          {diff.isNewFile ? (
            <span className="p2a-badge-success rounded border px-1.5 py-0.5 font-semibold">
              New file (+{diff.added})
            </span>
          ) : diff.added === 0 && diff.removed === 0 ? (
            <span className="p2a-muted">No changes vs Rust baseline</span>
          ) : (
            <>
              <span className="p2a-tok font-semibold">+{diff.added} added</span>
              <span className="p2a-tdanger font-semibold">-{diff.removed} removed</span>
              <span className="p2a-muted">{diff.unchanged} unchanged</span>
            </>
          )}
        </div>
      </div>
      <IdeCodeView
        code={diff.diffText || " "}
        language="diff"
        showLineNumbers
        fillHeight
        className="rounded-none border-0"
      />
    </div>
  );
};
