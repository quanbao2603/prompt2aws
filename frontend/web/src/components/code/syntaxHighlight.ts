export type CodeLanguage = "hcl" | "yaml" | "json" | "ts" | "diff" | "plain";

export type TokenKind =
  | "txt" | "ind" | "kw" | "blk" | "prop" | "str"
  | "ref" | "num" | "op" | "cmt" | "b0" | "b1" | "b2" | "add" | "del";

export type SyntaxToken = [TokenKind, string];

export interface HighlightedLine {
  tokens: SyntaxToken[];
  diff?: "add" | "del";
}

export const LANGUAGE_LABEL: Record<CodeLanguage, string> = {
  hcl: "HCL",
  yaml: "YAML",
  json: "JSON",
  ts: "TS",
  diff: "DIFF",
  plain: "TEXT"
};

export function inferCodeLanguage(hint?: string, filename?: string, code?: string): CodeLanguage {
  const h = (hint ?? "").toLowerCase().trim();
  const f = (filename ?? "").toLowerCase().trim();
  if (h === "diff" || /\.(diff|patch)$/.test(f)) return "diff";
  if (f.endsWith(".json") || h === "json" || h.includes("tfjson")) return "json";
  if (/terraform|\bhcl\b|^tf$/.test(h) || /\.(tf|tfvars|hcl)$/.test(f)) return "hcl";
  if (/cloudformation|^cfn$|^ya?ml$/.test(h) || /\.(ya?ml|template)$/.test(f)) return "yaml";
  if (/^(cdk|ts|typescript|tsx)$/.test(h) || /\.tsx?$/.test(f)) return "ts";
  if (code) {
    const t = code.trimStart();
    if (/^(resource|provider|terraform|locals|variable|data|output|module)\b/m.test(t)) return "hcl";
    if (/(AWSTemplateFormatVersion:|^Resources:|AWS::)/m.test(t)) return "yaml";
    if (/^(import|export)\s+/m.test(t) || /\bclass\s+\w+/.test(t)) return "ts";
    if (t[0] === "{" || t[0] === "[") return "json";
  }
  return "plain";
}

const KW_DECL = " terraform provider resource data variable output locals module backend dynamic lifecycle provisioner connection moved import removed check assert AWSTemplateFormatVersion Description Parameters Mappings Conditions Resources Outputs Metadata Transform Globals from export default class extends interface type const let function enum ";
const KW_REF = " var local each self path count true false null for in if return new constructor super this readonly public private protected static async await else of as undefined ";
const inList = (list: string, w: string) => list.includes(` ${w} `);
const BR: TokenKind[] = ["b0", "b1", "b2"];

const isWs = (c: string) => c <= " ";
const isDig = (c: string) => c >= "0" && c <= "9";
const isAlpha = (c: string) => /[a-z_]/i.test(c);
const isId = (c: string, d?: boolean) => /[\w$]/.test(c) || (!!d && c === "-");

const take = (s: string, i: number, p: (c: string) => boolean): number => {
  let j = i + 1;
  while (j < s.length && p(s[j])) j += 1;
  return j;
};
const ws = (s: string, i: number): number => {
  while (i < s.length && isWs(s[i])) i += 1;
  return i;
};
const pushTok = (out: SyntaxToken[], k: TokenKind, t: string): void => {
  if (!t) return;
  const p = out[out.length - 1];
  if (p && p[0] === k) p[1] += t;
  else out.push([k, t]);
};

function emitIndent(line: string, out: SyntaxToken[]): number {
  const i = ws(line, 0);
  if (!i) return 0;
  const cut = line.slice(0, i).replace(/\t/g, "  ").length >= 4 ? Math.min(2, i) : 0;
  if (cut) pushTok(out, "txt", line.slice(0, cut));
  pushTok(out, cut ? "ind" : "txt", line.slice(cut, i));
  return i;
}

function scanQuoted(line: string, start: number, out: SyntaxToken[], interp: boolean): number {
  const quote = line[start];
  if (!interp) {
    let j = start + 1;
    while (j < line.length) {
      if (line[j] === "\\") j += 2;
      else if (line[j] === '"') { j += 1; break; }
      else j += 1;
    }
    pushTok(out, line[ws(line, j)] === ":" ? "prop" : "str", line.slice(start, Math.min(j, line.length)));
    return j;
  }
  let i = start + 1;
  let buf = quote;
  while (i < line.length) {
    const ch = line[i];
    if (ch === "\\" && i + 1 < line.length) { buf += line.slice(i, i + 2); i += 2; continue; }
    if (ch === quote) { pushTok(out, "str", buf + quote); return i + 1; }
    if (ch === "$" && line[i + 1] === "{") {
      pushTok(out, "str", buf);
      buf = "";
      pushTok(out, "blk", "${");
      i += 2;
      let brace = 1, member = false;
      while (i < line.length && brace > 0) {
        const c = line[i];
        if (c === '"' || c === "'") { i = scanQuoted(line, i, out, true); member = false; }
        else if (c === "{" || c === "}") {
          brace += c === "{" ? 1 : -1;
          pushTok(out, brace ? BR[brace % 3] : "blk", c);
          i += 1;
        } else if (c === ".") { pushTok(out, "op", c); member = true; i += 1; }
        else if (isAlpha(c)) {
          const j = take(line, i, (x) => isId(x, true));
          const w = line.slice(i, j);
          pushTok(out, member ? "prop" : inList(KW_REF, w) ? "ref" : "txt", w);
          member = false;
          i = j;
        } else if (isDig(c)) {
          const j = take(line, i, (x) => isDig(x) || x === ".");
          pushTok(out, "num", line.slice(i, j));
          member = false;
          i = j;
        } else { pushTok(out, "op", c); i += 1; }
      }
      continue;
    }
    buf += ch;
    i += 1;
  }
  pushTok(out, "str", buf);
  return i;
}

export function highlightCode(code: string, lang: CodeLanguage): HighlightedLine[] {
  const lines = code.replace(/\r\n/g, "\n").split("\n");
  const isHcl = lang === "hcl", isYaml = lang === "yaml", isJson = lang === "json", isTs = lang === "ts", isDiff = lang === "diff";
  const result: HighlightedLine[] = [];
  let inBlock = false, heredoc: string | null = null, brDepth = 0;

  for (const raw of lines) {
    const out: SyntaxToken[] = [];
    let diff: "add" | "del" | undefined;
    if (isDiff) {
      if (raw.startsWith("@@")) {
        pushTok(out, "blk", raw);
        result.push({ tokens: out });
        continue;
      }
      if (raw.startsWith("+")) {
        diff = "add";
        pushTok(out, "add", raw);
        result.push({ tokens: out, diff });
        continue;
      }
      if (raw.startsWith("-")) {
        diff = "del";
        pushTok(out, "del", raw);
        result.push({ tokens: out, diff });
        continue;
      }
      pushTok(out, "txt", raw);
      result.push({ tokens: out });
      continue;
    }
    if (heredoc !== null) {
      const s = emitIndent(raw, out);
      if (raw.trim() === heredoc) { pushTok(out, "ref", heredoc); heredoc = null; }
      else pushTok(out, "str", raw.slice(s));
      result.push({ tokens: out });
      continue;
    }
    let i = 0;
    if (isHcl && !inBlock && /^[+-][ #a-z]/.test(raw)) { diff = raw[0] === "+" ? "add" : "del"; pushTok(out, diff, raw[0]); i = 1; }
    if (!inBlock) i += emitIndent(raw.slice(i), out);
    if (isYaml && raw.slice(i).trim() === "---") { pushTok(out, "op", raw.slice(i)); result.push({ tokens: out }); continue; }

    let prevDot = false;
    while (i < raw.length) {
      if (inBlock) {
        const end = raw.indexOf("*/", i);
        pushTok(out, "cmt", end === -1 ? raw.slice(i) : raw.slice(i, end + 2));
        i = end === -1 ? raw.length : end + 2;
        if (end !== -1) inBlock = false;
        continue;
      }
      const ch = raw[i];
      if (isWs(ch)) { const j = take(raw, i, isWs); pushTok(out, "txt", raw.slice(i, j)); i = j; continue; }
      if ((isHcl || isYaml) && ch === "#") { pushTok(out, "cmt", raw.slice(i)); break; }
      if ((isHcl || isTs) && ch === "/") {
        if (raw[i + 1] === "/") { pushTok(out, "cmt", raw.slice(i)); break; }
        if (raw[i + 1] === "*") { pushTok(out, "cmt", "/*"); i += 2; inBlock = true; continue; }
      }
      if (isHcl && ch === "<" && raw[i + 1] === "<") {
        const p = ws(raw, i + 2 + (raw[i + 2] === "-" ? 1 : 0));
        if (isAlpha(raw[p] ?? "")) {
          const q = take(raw, p, (x) => isId(x));
          pushTok(out, "op", raw.slice(i, p));
          heredoc = raw.slice(p, q);
          pushTok(out, "ref", heredoc);
          i = q;
          continue;
        }
      }
      if (isYaml && ch === "-" && (!raw[i + 1] || isWs(raw[i + 1]))) { pushTok(out, "op", ch); i += 1; continue; }
      if (isYaml && ch === "!") {
        const q = take(raw, i, (x) => isId(x));
        if (q > i + 1) { pushTok(out, "ref", raw.slice(i, q)); i = q; continue; }
      }
      if (ch === '"' || ((isYaml || isTs) && (ch === "'" || ch === "`"))) {
        i = scanQuoted(raw, i, out, !isJson);
        prevDot = false;
        continue;
      }
      if (ch === "{" || ch === "[" || ch === "(") {
        pushTok(out, BR[brDepth % 3], ch);
        if (!(isYaml || isJson) || ch === "{") brDepth += 1;
        i += 1; prevDot = false; continue;
      }
      if (ch === "}" || ch === "]" || ch === ")") {
        if (!(isYaml || isJson) || ch === "}") brDepth = Math.max(0, brDepth - 1);
        pushTok(out, BR[brDepth % 3], ch);
        i += 1; prevDot = false; continue;
      }
      if (isYaml && (isAlpha(ch) || isDig(ch))) {
        if (raw.startsWith("AWS::", i) || raw.startsWith("Fn::", i)) {
          const q = take(raw, i, (x) => isAlpha(x) || isDig(x) || x === ":");
          pushTok(out, raw[i] === "A" ? "blk" : "ref", raw.slice(i, q));
          i = q;
          continue;
        }
        const q = take(raw, i, (x) => isId(x, true));
        const w = raw.slice(i, q);
        const k = ws(raw, q);
        if (raw[k] === ":" && (!raw[k + 1] || isWs(raw[k + 1]))) {
          pushTok(out, inList(KW_DECL, w) ? "kw" : "prop", w);
          if (k > q) pushTok(out, "txt", raw.slice(q, k));
          pushTok(out, "op", ":");
          i = k + 1;
        } else {
          pushTok(out, inList(KW_REF, w) ? "ref" : isDig(w[0]) ? "num" : "txt", w);
          i = q;
        }
        continue;
      }
      if (!isYaml && (isHcl || isTs) && (isAlpha(ch) || ch === "$")) {
        const j = take(raw, i, (x) => isId(x, isHcl));
        const w = raw.slice(i, j);
        const k = ws(raw, j);
        const kind: TokenKind = isHcl
          ? (/^[=:](?![=>:])/.test(raw.slice(k)) || prevDot
              ? "prop"
              : inList(KW_DECL, w) ? "kw"
              : inList(KW_REF, w) ? "ref"
              : /^(?:\s*"(?:\\.|[^"])*")*\s*\{/.test(raw.slice(k)) ? "blk" : "txt")
          : inList(KW_DECL, w) || w === "var"
            ? "kw"
            : inList(KW_REF, w) ? "ref"
            : (raw[k] === ":" && raw[k + 1] !== ":") || prevDot ? "prop"
            : /^[A-Z]/.test(w) ? "blk" : "txt";
        pushTok(out, kind, w);
        prevDot = false; i = j; continue;
      }
      if (isDig(ch) || ((isHcl || isJson) && ch === "-" && isDig(raw[i + 1] ?? "") && !prevDot)) {
        const j = take(raw, i, (x) => isDig(x) || x === ".");
        pushTok(out, "num", raw.slice(i, j));
        prevDot = false; i = j; continue;
      }
      if (isJson) {
        const lit = /^(true|false|null)/.exec(raw.slice(i));
        if (lit) { pushTok(out, "ref", lit[0]); i += lit[0].length; continue; }
      }
      if (ch === ".") { pushTok(out, "op", ch); prevDot = isHcl || isTs; i += 1; continue; }
      pushTok(out, "op", ch);
      prevDot = false; i += 1;
    }
    result.push(diff ? { tokens: out, diff } : { tokens: out });
  }
  return result;
}
