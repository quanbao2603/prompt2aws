import { Fragment, useEffect, useLayoutEffect, useMemo, useRef, useState, type ReactNode } from "react";

import { highlightCode, type CodeLanguage, type HighlightedLine } from "./syntaxHighlight";

const PAIRS: Record<string, string> = { '"': '"', "'": "'", "{": "}", "[": "]", "(": ")" };
const CLOSERS = Object.values(PAIRS);

function renderGutter(lines: HighlightedLine[], active?: number): ReactNode {
  return lines.map((_, idx) => (
    <div key={idx} className={`p2a-ide-ln${active === idx + 1 ? " p2a-ide-ln-act" : ""}`}>{idx + 1}</div>
  ));
}

function renderLines(lines: HighlightedLine[], active: number | undefined, addNl: boolean): ReactNode {
  return lines.map((line, idx) => (
    <Fragment key={idx}>
      <span
        className={`p2a-ide-line${
          active === idx + 1 ? " p2a-ide-line-act" : line.diff ? ` p2a-ide-line-${line.diff}` : ""
        }`}
      >
        {line.tokens.map(([k, t], ti) =>
          k === "txt" ? t : <span key={ti} className={`p2a-syn-${k}`}>{t}</span>
        )}
      </span>
      {addNl && idx < lines.length - 1 ? "\n" : null}
    </Fragment>
  ));
}

export interface IdeCodeViewProps {
  code: string;
  language?: CodeLanguage;
  showLineNumbers?: boolean;
  compact?: boolean;
  fillHeight?: boolean;
  className?: string;
  highlightLine?: number | null;
  highlightRequestKey?: number;
}

export const IdeCodeView = ({
  code,
  language = "plain",
  showLineNumbers = true,
  compact = false,
  fillHeight = false,
  className = "",
  highlightLine = null,
  highlightRequestKey = 0
}: IdeCodeViewProps) => {
  const boxRef = useRef<HTMLDivElement | null>(null);
  const norm = useMemo(() => code.replace(/\r\n/g, "\n").replace(/\n$/, ""), [code]);
  const lines = useMemo(() => highlightCode(norm, language), [norm, language]);

  useEffect(() => {
    if (!highlightLine || highlightLine < 1 || !boxRef.current) return;
    const stride = compact ? 18 : 20;
    boxRef.current.scrollTop = Math.max(0, (highlightLine - 1) * stride - 80);
  }, [highlightLine, highlightRequestKey, code, compact]);

  return (
    <div
      ref={boxRef}
      className={`p2a-ide-box${compact ? " p2a-ide-box-compact" : ""}${fillHeight ? " min-h-0 flex-1" : ""} ${className}`}
    >
      {showLineNumbers ? <div aria-hidden="true" className="p2a-ide-gutter">{renderGutter(lines, highlightLine ?? undefined)}</div> : null}
      <pre className="p2a-ide-pre"><code>{renderLines(lines, highlightLine ?? undefined, true)}</code></pre>
    </div>
  );
};

export interface IdeCodeEditorProps {
  ariaLabel: string;
  value: string;
  onChange?: (next: string) => void;
  readOnly?: boolean;
  language?: CodeLanguage;
  className?: string;
}

export const IdeCodeEditor = ({
  ariaLabel,
  value,
  onChange,
  readOnly = false,
  language = "plain",
  className = ""
}: IdeCodeEditorProps) => {
  const gutterRef = useRef<HTMLDivElement | null>(null);
  const underRef = useRef<HTMLPreElement | null>(null);
  const taRef = useRef<HTMLTextAreaElement | null>(null);
  const selRef = useRef<[number, number] | null>(null);
  const [activeLine, setActiveLine] = useState(1);

  const lines = useMemo(() => highlightCode(value.replace(/\r\n/g, "\n"), language), [value, language]);
  const lineAt = (text: string, pos: number) => text.slice(0, Math.min(pos, text.length)).split("\n").length;
  const syncLine = (e: { currentTarget: HTMLTextAreaElement }) =>
    setActiveLine(lineAt(e.currentTarget.value, e.currentTarget.selectionStart ?? 0));

  useLayoutEffect(() => {
    const sel = selRef.current;
    if (!sel || !taRef.current) return;
    selRef.current = null;
    taRef.current.setSelectionRange(sel[0], sel[1]);
    setActiveLine(lineAt(value, sel[1]));
  }, [value]);

  const commit = (next: string, sel: [number, number]) => {
    selRef.current = sel;
    onChange?.(next);
  };

  const onKey = (e: React.KeyboardEvent<HTMLTextAreaElement>) => {
    if (readOnly || e.ctrlKey || e.metaKey || e.altKey) return;
    const ta = e.currentTarget, s = ta.selectionStart, en = ta.selectionEnd, key = e.key;
    if (key === "Escape") { ta.blur(); return; }

    if (key === "Tab") {
      e.preventDefault();
      const ls = value.lastIndexOf("\n", s - 1) + 1;
      if (!e.shiftKey) {
        if (s !== en && value.slice(s, en).includes("\n")) {
          const rep = value.slice(ls, en).replace(/^/gm, "  ");
          commit(value.slice(0, ls) + rep + value.slice(en), [s + 2, en + rep.split("\n").length * 2]);
        } else commit(value.slice(0, s) + "  " + value.slice(en), [s + 2, s + 2]);
      } else {
        const le = value.indexOf("\n", en), endIdx = le === -1 ? value.length : le;
        let d0 = 0, dt = 0;
        const rep = value.slice(ls, endIdx).split("\n").map((l, idx) => {
          const d = l.startsWith("  ") ? 2 : l.startsWith(" ") || l.startsWith("\t") ? 1 : 0;
          if (!idx) d0 = d;
          dt += d;
          return l.slice(d);
        }).join("\n");
        commit(value.slice(0, ls) + rep + value.slice(endIdx), [Math.max(ls, s - d0), Math.max(ls, en - dt)]);
      }
      return;
    }

    if (key === "Enter") {
      e.preventDefault();
      const ls = value.lastIndexOf("\n", s - 1) + 1;
      const beforeLine = value.slice(ls, s);
      const ind = /^[ \t]*/.exec(beforeLine)?.[0] ?? "";
      const prev = beforeLine.trimEnd().slice(-1);
      const open = prev === "{" || prev === "[" || (language === "yaml" && prev === ":");
      const pair = open && ((prev === "{" && value[en] === "}") || (prev === "[" && value[en] === "]"));
      const ins = pair ? `\n${ind}  \n${ind}` : `\n${ind}${open ? "  " : ""}`;
      const pos = pair ? s + ind.length + 3 : s + ins.length;
      commit(value.slice(0, s) + ins + value.slice(en), [pos, pos]);
      return;
    }

    if (key === "Backspace" && s === en && s > 0 && PAIRS[value[s - 1]] === value[s]) {
      e.preventDefault();
      commit(value.slice(0, s - 1) + value.slice(s + 1), [s - 1, s - 1]);
      return;
    }

    if (s === en && CLOSERS.includes(key) && value[s] === key) {
      e.preventDefault();
      ta.setSelectionRange(s + 1, s + 1);
      setActiveLine(lineAt(value, s + 1));
      return;
    }

    const close = PAIRS[key];
    if (!close) return;
    const q = key === '"' || key === "'", next = value[s] ?? "", prev = value[s - 1] ?? "";
    if (s !== en) {
      e.preventDefault();
      commit(value.slice(0, s) + key + value.slice(s, en) + close + value.slice(en), [s + 1, en + 1]);
    } else if ((!next || /[\s),;:]/.test(next)) && next !== close && (!q || (!/[A-Za-z0-9_]/.test(prev) && prev !== key))) {
      e.preventDefault();
      commit(value.slice(0, s) + key + close + value.slice(en), [s + 1, s + 1]);
    }
  };

  return (
    <div className={`p2a-ide-ed ${className}`}>
      <div ref={gutterRef} aria-hidden="true" className="p2a-ide-gutter">{renderGutter(lines, activeLine)}</div>
      <div className="p2a-ide-stage">
        <pre ref={underRef} aria-hidden="true" className="p2a-ide-layer p2a-ide-under">
          <code>{renderLines(lines, activeLine, false)}</code>
        </pre>
        <textarea
          ref={taRef}
          aria-label={ariaLabel}
          readOnly={readOnly}
          value={value}
          onChange={(e) => onChange?.(e.target.value)}
          onKeyDown={onKey}
          onScroll={(e) => {
            const ta = e.currentTarget;
            if (gutterRef.current) gutterRef.current.scrollTop = ta.scrollTop;
            if (underRef.current) {
              underRef.current.scrollTop = ta.scrollTop;
              underRef.current.scrollLeft = ta.scrollLeft;
            }
          }}
          onClick={syncLine}
          onKeyUp={syncLine}
          onSelect={syncLine}
          onFocus={syncLine}
          spellCheck={false}
          autoCapitalize="off"
          autoComplete="off"
          autoCorrect="off"
          wrap="off"
          className="p2a-ide-layer p2a-ide-ta"
        />
      </div>
    </div>
  );
};
