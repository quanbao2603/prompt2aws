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
const WORKBENCH_TAB_OWNER = "src/components/workbench/tabRegistry.tsx";
const EXPORT_FORMAT_OWNER = "src/api/exportFormatRegistry.ts";
const EXPORT_FORMAT_TYPE_NAMES = new Set([
  "ExportFormat",
  "ExportBundleFormat",
  "CopyableExportFormat",
  "AnyExportFormat"
]);
const ARITHMETIC_MUTATION_OPS = new Set([
  ts.SyntaxKind.PlusToken,
  ts.SyntaxKind.MinusToken,
  ts.SyntaxKind.PlusEqualsToken,
  ts.SyntaxKind.MinusEqualsToken
]);

function isDocumentRevisionExpr(expr) {
  if (!expr) return false;
  if (ts.isParenthesizedExpression(expr)) return isDocumentRevisionExpr(expr.expression);
  if (ts.isIdentifier(expr)) return expr.text === "document_revision";
  if (ts.isPropertyAccessExpression(expr)) return expr.name.text === "document_revision";
  return false;
}

function isArithmeticMutationExpr(expr) {
  if (!expr) return false;
  if (ts.isParenthesizedExpression(expr)) return isArithmeticMutationExpr(expr.expression);
  if (ts.isBinaryExpression(expr) && ARITHMETIC_MUTATION_OPS.has(expr.operatorToken.kind)) {
    return true;
  }
  if (
    (ts.isPrefixUnaryExpression(expr) || ts.isPostfixUnaryExpression(expr)) &&
    (expr.operator === ts.SyntaxKind.PlusPlusToken || expr.operator === ts.SyntaxKind.MinusMinusToken)
  ) {
    return true;
  }
  return false;
}

function getPropertyAssignmentName(nameNode) {
  if (ts.isIdentifier(nameNode) || ts.isStringLiteral(nameNode)) {
    return nameNode.text;
  }
  return "";
}

function getNamedBindingsIdentifiers(clause) {
  const names = [];
  if (!clause) return names;
  if (ts.isImportClause(clause)) {
    if (clause.name) names.push(clause.name.text);
    if (clause.namedBindings && ts.isNamedImports(clause.namedBindings)) {
      for (const el of clause.namedBindings.elements) {
        names.push((el.propertyName ?? el.name).text);
      }
    }
  } else if (ts.isNamedExports(clause)) {
    for (const el of clause.elements) {
      names.push((el.propertyName ?? el.name).text);
    }
  }
  return names;
}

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

    // 9. SSE client must never call transport.dispose() (S0-7 / Gate 8)
    if (!isTest && normRel === "src/api/sseClient.ts" && ts.isCallExpression(node)) {
      const expr = node.expression;
      const isDisposeProp =
        (ts.isPropertyAccessExpression(expr) && expr.name.text === "dispose") ||
        (ts.isElementAccessExpression(expr) &&
          ts.isStringLiteral(expr.argumentExpression) &&
          expr.argumentExpression.text === "dispose");
      if (isDisposeProp) {
        report(
          node,
          "architecture/no-sse-transport-dispose",
          "transport.dispose() is forbidden inside src/api/sseClient.ts (SSE cleanup must not dispose the shared HttpTransport)"
        );
      }
    }

    // 10. Duck-type `isHttpCapable` is forbidden anywhere in frontend/web/src/ (S1-4 / Gate 8)
    if (
      (ts.isIdentifier(node) && node.text === "isHttpCapable") ||
      (ts.isStringLiteral(node) && node.text === "isHttpCapable")
    ) {
      report(
        node,
        "architecture/no-duck-type-http-capable",
        "Duck-type 'isHttpCapable' is forbidden in frontend/web/src/ (use SseSessionBridge directly)"
      );
    }

    // 11. Client-computed `document_revision + 1` or manual increment in src/hooks/ (S0-7 / Gate 8)
    if (!isTest && normRel.startsWith("src/hooks/")) {
      if (
        ts.isBinaryExpression(node) &&
        ARITHMETIC_MUTATION_OPS.has(node.operatorToken.kind) &&
        (isDocumentRevisionExpr(node.left) || isDocumentRevisionExpr(node.right))
      ) {
        report(
          node,
          "architecture/no-client-revision-increment",
          "Client-side arithmetic on 'document_revision' is forbidden in src/hooks/; backend owns revision increment"
        );
      }
      if (
        (ts.isPrefixUnaryExpression(node) || ts.isPostfixUnaryExpression(node)) &&
        (node.operator === ts.SyntaxKind.PlusPlusToken || node.operator === ts.SyntaxKind.MinusMinusToken) &&
        isDocumentRevisionExpr(node.operand)
      ) {
        report(
          node,
          "architecture/no-client-revision-increment",
          "Client-side increment/decrement on 'document_revision' is forbidden in src/hooks/"
        );
      }
      if (
        ts.isPropertyAssignment(node) &&
        getPropertyAssignmentName(node.name) === "document_revision" &&
        isArithmeticMutationExpr(node.initializer)
      ) {
        report(
          node,
          "architecture/no-client-revision-increment",
          "Manual 'document_revision:' arithmetic increment is forbidden in src/hooks/; assign the server-returned revision"
        );
      }
    }

    // 12. Single-source registry types: WorkbenchTab / ExportFormat outside registries (S3-6 / Gate 8)
    if (!isTest) {
      if (
        (ts.isTypeAliasDeclaration(node) ||
          ts.isInterfaceDeclaration(node) ||
          ts.isEnumDeclaration(node)) &&
        node.name
      ) {
        const typeName = node.name.text;
        if (typeName === "WorkbenchTab" && normRel !== WORKBENCH_TAB_OWNER) {
          report(
            node,
            "architecture/no-duplicate-registry-types",
            `Duplicate 'WorkbenchTab' definition is forbidden outside ${WORKBENCH_TAB_OWNER}`
          );
        }
        if (EXPORT_FORMAT_TYPE_NAMES.has(typeName) && normRel !== EXPORT_FORMAT_OWNER) {
          report(
            node,
            "architecture/no-duplicate-registry-types",
            `Duplicate '${typeName}' definition is forbidden outside ${EXPORT_FORMAT_OWNER}`
          );
        }
      }
      if (normRel === "src/api/types/document.ts") {
        if (ts.isImportDeclaration(node) && ts.isStringLiteral(node.moduleSpecifier)) {
          const spec = node.moduleSpecifier.text;
          const imported = getNamedBindingsIdentifiers(node.importClause);
          if (imported.includes("WorkbenchTab") && !/(?:^|\/)tabRegistry(?:\.tsx?)?$/.test(spec)) {
            report(
              node,
              "architecture/no-duplicate-registry-types",
              "src/api/types/document.ts must import WorkbenchTab strictly from tabRegistry.tsx"
            );
          }
          if (
            imported.some((name) => EXPORT_FORMAT_TYPE_NAMES.has(name)) &&
            !/(?:^|\/)exportFormatRegistry(?:\.tsx?)?$/.test(spec)
          ) {
            report(
              node,
              "architecture/no-duplicate-registry-types",
              "src/api/types/document.ts must import ExportFormat types strictly from exportFormatRegistry.ts"
            );
          }
        }
        if (
          ts.isExportDeclaration(node) &&
          node.moduleSpecifier &&
          ts.isStringLiteral(node.moduleSpecifier) &&
          node.exportClause &&
          ts.isNamedExports(node.exportClause)
        ) {
          const spec = node.moduleSpecifier.text;
          const exported = getNamedBindingsIdentifiers(node.exportClause);
          if (exported.includes("WorkbenchTab") && !/(?:^|\/)tabRegistry(?:\.tsx?)?$/.test(spec)) {
            report(
              node,
              "architecture/no-duplicate-registry-types",
              "src/api/types/document.ts must re-export WorkbenchTab strictly from tabRegistry.tsx"
            );
          }
          if (
            exported.some((name) => EXPORT_FORMAT_TYPE_NAMES.has(name)) &&
            !/(?:^|\/)exportFormatRegistry(?:\.tsx?)?$/.test(spec)
          ) {
            report(
              node,
              "architecture/no-duplicate-registry-types",
              "src/api/types/document.ts must re-export ExportFormat types strictly from exportFormatRegistry.ts"
            );
          }
        }
      }
    }

    // 13. Ban circular `cbRef` bridge re-introduction in useWorkbenchState.ts (S4-4 / Gate 8)
    if (!isTest && normRel === "src/hooks/useWorkbenchState.ts" && ts.isIdentifier(node) && node.text === "cbRef") {
      report(
        node,
        "architecture/no-workbench-cbref",
        "Circular 'cbRef' bridge is forbidden in src/hooks/useWorkbenchState.ts"
      );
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
