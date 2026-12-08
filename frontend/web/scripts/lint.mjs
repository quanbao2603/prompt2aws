import fs from "node:fs";
import path from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import ts from "typescript";

const FORBIDDEN_STORAGE = new Set(["localStorage", "sessionStorage", "indexedDB"]);
const GLOBAL_HOSTS = new Set(["window", "globalThis", "self"]);
const FORBIDDEN_RUST_RULES = new Set([
  "CONTAINER_ALLOWED_PARENTS",
  "planVisualHierarchySync",
  "collectUnpinnedLayoutAnchors"
]);
const RAW_FETCH_ALLOWLIST = new Set(["src/api/httpTransport.ts", "src/api/sseClient.ts"]);
const TIMER_SETTERS = new Set(["setTimeout", "setInterval", "setImmediate"]);

function toPosixRel(filePath, rootDir) {
  const rel = path.relative(rootDir, filePath).replace(/\\/g, "/");
  return rel.startsWith("src/") ? rel : `src/${rel.replace(/^\/+/, "")}`;
}

function isTestFile(relPath) {
  return /\.(test|spec)\.(ts|tsx)$/.test(relPath);
}

function isTypePosition(node) {
  let cur = node.parent;
  while (cur) {
    if (
      ts.isTypeNode(cur) ||
      ts.isTypeAliasDeclaration(cur) ||
      ts.isInterfaceDeclaration(cur) ||
      ts.isTypeParameterDeclaration(cur) ||
      ts.isPropertySignature(cur) ||
      ts.isMethodSignature(cur)
    ) {
      return true;
    }
    if (ts.isBlock(cur) || ts.isCallExpression(cur) || ts.isVariableStatement(cur)) {
      return false;
    }
    cur = cur.parent;
  }
  return false;
}

function isDeclarationName(node) {
  const p = node.parent;
  if (!p) return false;
  if (
    (ts.isPropertyAccessExpression(p) && p.name === node) ||
    (ts.isPropertyAssignment(p) && p.name === node) ||
    (ts.isBindingElement(p) && p.propertyName === node) ||
    (ts.isVariableDeclaration(p) && p.name === node) ||
    (ts.isParameter(p) && p.name === node) ||
    (ts.isFunctionDeclaration(p) && p.name === node) ||
    (ts.isMethodDeclaration(p) && p.name === node) ||
    (ts.isImportSpecifier(p) && (p.name === node || p.propertyName === node))
  ) {
    return true;
  }
  return false;
}

function isDocumentExpr(expr) {
  if (ts.isIdentifier(expr) && expr.text === "document") return true;
  return (
    ts.isPropertyAccessExpression(expr) &&
    ts.isIdentifier(expr.expression) &&
    GLOBAL_HOSTS.has(expr.expression.text) &&
    expr.name.text === "document"
  );
}

function isFunctionNode(n) {
  return (
    ts.isFunctionDeclaration(n) ||
    ts.isFunctionExpression(n) ||
    ts.isArrowFunction(n) ||
    ts.isMethodDeclaration(n)
  );
}

function enclosingFn(node) {
  let cur = node.parent;
  while (cur) {
    if (isFunctionNode(cur)) return cur;
    cur = cur.parent;
  }
  return null;
}

function getFnName(fn) {
  if (
    (ts.isFunctionDeclaration(fn) || ts.isMethodDeclaration(fn) || ts.isFunctionExpression(fn)) &&
    fn.name &&
    ts.isIdentifier(fn.name)
  ) {
    return fn.name.text;
  }
  if (fn.parent && ts.isVariableDeclaration(fn.parent) && ts.isIdentifier(fn.parent.name)) {
    return fn.parent.name.text;
  }
  return "";
}

function collectBindingNames(bindingName, out) {
  if (ts.isIdentifier(bindingName)) {
    out.add(bindingName.text);
  } else if (ts.isObjectBindingPattern(bindingName) || ts.isArrayBindingPattern(bindingName)) {
    for (const el of bindingName.elements) {
      if (ts.isBindingElement(el)) collectBindingNames(el.name, out);
    }
  }
}

function collectOwnScopeDeclarations(fn) {
  const names = new Set();
  for (const param of fn.parameters ?? []) {
    collectBindingNames(param.name, names);
  }
  function scan(n) {
    if (n !== fn && isFunctionNode(n)) return;
    if (ts.isVariableDeclaration(n)) {
      collectBindingNames(n.name, names);
    } else if (ts.isFunctionDeclaration(n) && n.name) {
      names.add(n.name.text);
    }
    ts.forEachChild(n, scan);
  }
  if (fn.body) scan(fn.body);
  return names;
}

function hasUseStateOrJsx(fn) {
  let found = false;
  function scan(n) {
    if (found) return;
    if (n !== fn && isFunctionNode(n)) return;
    if (ts.isJsxElement(n) || ts.isJsxSelfClosingElement(n) || ts.isJsxFragment(n)) {
      found = true;
      return;
    }
    if (ts.isCallExpression(n) && ts.isIdentifier(n.expression) && n.expression.text === "useState") {
      found = true;
      return;
    }
    ts.forEachChild(n, scan);
  }
  if (fn.body) scan(fn.body);
  return found;
}

function effectReferencesOuterScope(effectCallback, outerNames) {
  if (!effectCallback || outerNames.size === 0) return false;
  const localNames = isFunctionNode(effectCallback)
    ? collectOwnScopeDeclarations(effectCallback)
    : new Set();
  let referenced = false;
  function scan(n) {
    if (referenced) return;
    if (ts.isIdentifier(n) && !isTypePosition(n) && !isDeclarationName(n)) {
      if (outerNames.has(n.text) && !localNames.has(n.text)) {
        referenced = true;
        return;
      }
    }
    ts.forEachChild(n, scan);
  }
  scan(effectCallback);
  return referenced;
}

/**
 * Runs AST lint rules over a single TypeScript/TSX file.
 * @param {string} relPath POSIX path like `src/api/httpTransport.ts`
 * @param {string} sourceText
 * @returns {Array<{ file: string; line: number; col: number; rule: string; message: string }>}
 */
export function lintSourceText(relPath, sourceText) {
  const normRel = relPath.replace(/\\/g, "/");
  const isTest = isTestFile(normRel);
  const scriptKind = normRel.endsWith(".tsx") ? ts.ScriptKind.TSX : ts.ScriptKind.TS;
  const sf = ts.createSourceFile(normRel, sourceText, ts.ScriptTarget.Latest, true, scriptKind);
  const violations = [];

  const report = (node, rule, message) => {
    const pos = sf.getLineAndCharacterOfPosition(node.getStart(sf));
    violations.push({ file: normRel, line: pos.line + 1, col: pos.character + 1, rule, message });
  };

  function visit(node) {
    // 1. Forbidden duplicated Rust core rules (all files)
    if (ts.isIdentifier(node) && FORBIDDEN_RUST_RULES.has(node.text)) {
      report(node, "architecture/no-duplicated-rust-rules", `Forbidden duplicated Rust rule symbol '${node.text}'`);
    }

    // 2. Forbidden unsafe DOM APIs (all files)
    if (ts.isJsxAttribute(node) && ts.isIdentifier(node.name) && node.name.text === "dangerouslySetInnerHTML") {
      report(node, "security/no-unsafe-dom", "dangerouslySetInnerHTML is forbidden");
    }
    if (
      ts.isPropertyAccessExpression(node) &&
      (node.name.text === "innerHTML" || node.name.text === "outerHTML")
    ) {
      report(node, "security/no-unsafe-dom", `.${node.name.text} is forbidden`);
    }
    if (ts.isCallExpression(node)) {
      const expr = node.expression;
      const isGlobalProp =
        ts.isPropertyAccessExpression(expr) &&
        ts.isIdentifier(expr.expression) &&
        GLOBAL_HOSTS.has(expr.expression.text);

      if ((ts.isIdentifier(expr) && expr.text === "eval") || (isGlobalProp && expr.name.text === "eval")) {
        report(node, "security/no-unsafe-dom", "eval() is forbidden");
      }
      if ((ts.isIdentifier(expr) && expr.text === "Function") || (isGlobalProp && expr.name.text === "Function")) {
        report(node, "security/no-unsafe-dom", "Function() constructor is forbidden");
      }
      if (
        ts.isPropertyAccessExpression(expr) &&
        isDocumentExpr(expr.expression) &&
        (expr.name.text === "write" || expr.name.text === "writeln")
      ) {
        report(node, "security/no-unsafe-dom", `document.${expr.name.text}() is forbidden`);
      }

      // 3. Forbidden raw fetch() outside httpTransport.ts and sseClient.ts (production files)
      if (
        !isTest &&
        !RAW_FETCH_ALLOWLIST.has(normRel) &&
        ((ts.isIdentifier(expr) && expr.text === "fetch") || (isGlobalProp && expr.name.text === "fetch"))
      ) {
        report(node, "architecture/no-raw-fetch", "Raw fetch() is only allowed in src/api/httpTransport.ts and src/api/sseClient.ts");
      }

      // 4. Production console.log ban
      if (
        !isTest &&
        ts.isPropertyAccessExpression(expr) &&
        ts.isIdentifier(expr.expression) &&
        expr.expression.text === "console" &&
        expr.name.text === "log"
      ) {
        report(node, "hygiene/no-console-log", "console.log() is forbidden in production src/");
      }

      // 5. React useEffect missing dependency array when reading component state/props
      if (
        !isTest &&
        ((ts.isIdentifier(expr) && expr.text === "useEffect") ||
          (ts.isPropertyAccessExpression(expr) &&
            ts.isIdentifier(expr.expression) &&
            expr.expression.text === "React" &&
            expr.name.text === "useEffect")) &&
        node.arguments.length < 2
      ) {
        const compFn = enclosingFn(node);
        const outerNames = compFn ? collectOwnScopeDeclarations(compFn) : new Set();
        if (effectReferencesOuterScope(node.arguments[0], outerNames)) {
          report(node, "react/use-effect-deps", "useEffect() referencing component state/props must provide an explicit dependency array");
        }
      }

      // 6. Direct set* state call at top-level render body
      if (!isTest && ts.isIdentifier(expr) && /^set[A-Z]/.test(expr.text) && !TIMER_SETTERS.has(expr.text)) {
        const fn = enclosingFn(node);
        if (fn && hasUseStateOrJsx(fn)) {
          const fnName = getFnName(fn);
          if (/^[A-Z]/.test(fnName) || /^use[A-Z]/.test(fnName) || hasUseStateOrJsx(fn)) {
            report(node, "react/no-render-set-state", `Direct state setter '${expr.text}()' in render body causes infinite re-renders`);
          }
        }
      }
    }

    if (ts.isNewExpression(node)) {
      const expr = node.expression;
      const isGlobalFn =
        ts.isPropertyAccessExpression(expr) &&
        ts.isIdentifier(expr.expression) &&
        GLOBAL_HOSTS.has(expr.expression.text) &&
        expr.name.text === "Function";
      if ((ts.isIdentifier(expr) && expr.text === "Function") || isGlobalFn) {
        report(node, "security/no-unsafe-dom", "new Function() is forbidden");
      }
    }

    // 7. Forbidden browser storage (production files)
    if (!isTest) {
      if (
        ts.isIdentifier(node) &&
        FORBIDDEN_STORAGE.has(node.text) &&
        !isTypePosition(node) &&
        !isDeclarationName(node)
      ) {
        report(node, "security/no-browser-storage", `Forbidden browser storage '${node.text}' (session credentials must stay in RAM)`);
      }
      if (
        ts.isPropertyAccessExpression(node) &&
        FORBIDDEN_STORAGE.has(node.name.text) &&
        ts.isIdentifier(node.expression) &&
        GLOBAL_HOSTS.has(node.expression.text)
      ) {
        report(node, "security/no-browser-storage", `Forbidden browser storage '${node.expression.text}.${node.name.text}'`);
      }
      if (
        ts.isPropertyAccessExpression(node) &&
        node.name.text === "cookie" &&
        isDocumentExpr(node.expression)
      ) {
        report(node, "security/no-browser-storage", "document.cookie access is forbidden");
      }
    }

    // 8. Non-null assertions `!` in src/api/ production modules
    if (!isTest && normRel.startsWith("src/api/") && ts.isNonNullExpression(node)) {
      report(node, "boundary/no-non-null-assertion-in-api", "Non-null assertion '!' is forbidden on API DTOs inside src/api/");
    }

    ts.forEachChild(node, visit);
  }

  visit(sf);
  return violations;
}

function walkSourceFiles(dir) {
  const out = [];
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) {
      out.push(...walkSourceFiles(full));
    } else if (/\.(ts|tsx)$/.test(entry.name)) {
      out.push(full);
    }
  }
  return out.sort();
}

export function lintDirectory(srcDir, projectRoot = path.resolve(srcDir, "..")) {
  const files = walkSourceFiles(srcDir);
  const violations = [];
  for (const file of files) {
    const rel = toPosixRel(file, projectRoot);
    const text = fs.readFileSync(file, "utf8");
    violations.push(...lintSourceText(rel, text));
  }
  return { filesScanned: files.length, violations };
}

const isCli =
  process.argv[1] && import.meta.url === pathToFileURL(path.resolve(process.argv[1])).href;

if (isCli) {
  const here = path.dirname(fileURLToPath(import.meta.url));
  const defaultSrc = path.resolve(here, "..", "src");
  const targetDir = process.argv[2] ? path.resolve(process.argv[2]) : defaultSrc;
  const projectRoot = path.resolve(targetDir, "..");
  const { filesScanned, violations } = lintDirectory(targetDir, projectRoot);
  if (violations.length > 0) {
    for (const v of violations) {
      console.error(`${v.file}:${v.line}:${v.col} [${v.rule}] ${v.message}`);
    }
    console.error(`\nAST lint failed: ${violations.length} violation(s) across ${filesScanned} files.`);
    process.exit(1);
  }
  console.log(`AST lint passed: ${filesScanned} files checked, 0 violations.`);
}
