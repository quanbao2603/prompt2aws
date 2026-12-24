import fs from "node:fs";
import path from "node:path";
import zlib from "node:zlib";
import { fileURLToPath } from "node:url";

const here = path.dirname(fileURLToPath(import.meta.url));
const distDir = path.resolve(here, "..", "dist");
const assetsDir = path.join(distDir, "assets");
const indexHtmlPath = path.join(distDir, "index.html");
const manifestPath = path.join(distDir, ".vite", "manifest.json");

const BUDGETS_KIB_GZIP = {
  appCoreMax: 25,
  initialLoadGzipMax: 215,
  lazyChunkMax: 15,
  lazyTotalGzipMax: 195,
  singleVendorChunkMax: 100,
  stylesMax: 25
};

const VENDOR_CHUNK_PREFIXES = ["react-vendor-", "react-flow-", "icons-vendor-"];

if (!fs.existsSync(assetsDir)) {
  console.error(`dist/assets not found at ${assetsDir}. Run "npm run build" first.`);
  process.exit(1);
}
if (!fs.existsSync(indexHtmlPath)) {
  console.error(`dist/index.html not found at ${indexHtmlPath}. Run "npm run build" first.`);
  process.exit(1);
}
if (!fs.existsSync(manifestPath)) {
  console.error(`dist/.vite/manifest.json not found at ${manifestPath}. Enable build.manifest: true in vite.config.ts.`);
  process.exit(1);
}

const files = fs
  .readdirSync(assetsDir)
  .filter((f) => f.endsWith(".js") || f.endsWith(".css"))
  .sort();

let totalGzip = 0;
let totalRaw = 0;
let lazyGzip = 0;
const violations = [];
const rows = [];
const gzipByRelPath = new Map();

for (const file of files) {
  const full = path.join(assetsDir, file);
  const raw = fs.readFileSync(full);
  const gz = zlib.gzipSync(raw, { level: 9 });
  const rawKiB = raw.length / 1024;
  const gzKiB = gz.length / 1024;
  totalRaw += raw.length;
  totalGzip += gz.length;
  gzipByRelPath.set(`assets/${file}`, gz.length);

  let role = "lazy-chunk";
  let limit = BUDGETS_KIB_GZIP.lazyChunkMax;
  if (file.startsWith("index-") && file.endsWith(".js")) {
    role = "app-core";
    limit = BUDGETS_KIB_GZIP.appCoreMax;
  } else if (file.endsWith(".css")) {
    role = "styles";
    limit = BUDGETS_KIB_GZIP.stylesMax;
  } else if (VENDOR_CHUNK_PREFIXES.some((prefix) => file.startsWith(prefix))) {
    role = "vendor-chunk";
    limit = BUDGETS_KIB_GZIP.singleVendorChunkMax;
  }
  if (role === "lazy-chunk") lazyGzip += gz.length;

  if (gzKiB > limit) {
    violations.push(`${file} (${role}): ${gzKiB.toFixed(2)} KiB gzip > ${limit} KiB limit`);
  }
  rows.push({ file, role, rawKiB: rawKiB.toFixed(2), gzKiB: gzKiB.toFixed(2), limitKiB: limit });
}

const html = fs.readFileSync(indexHtmlPath, "utf8");
const manifest = JSON.parse(fs.readFileSync(manifestPath, "utf8"));

const byFile = new Map();
for (const entry of Object.values(manifest)) {
  if (entry && typeof entry.file === "string") {
    byFile.set(entry.file, entry);
  }
}

const entryAssetPaths = new Set();
for (const m of html.matchAll(/<script\b[^>]*\btype=["']module["'][^>]*\bsrc=["']([^"']+)["'][^>]*>/gi)) {
  entryAssetPaths.add(m[1].replace(/^\/+/, ""));
}
for (const m of html.matchAll(/<script\b[^>]*\bsrc=["']([^"']+)["'][^>]*\btype=["']module["'][^>]*>/gi)) {
  entryAssetPaths.add(m[1].replace(/^\/+/, ""));
}
for (const m of html.matchAll(/<link\b[^>]*\brel=["']stylesheet["'][^>]*\bhref=["']([^"']+)["'][^>]*>/gi)) {
  entryAssetPaths.add(m[1].replace(/^\/+/, ""));
}
for (const m of html.matchAll(/<link\b[^>]*\bhref=["']([^"']+)["'][^>]*\brel=["']stylesheet["'][^>]*>/gi)) {
  entryAssetPaths.add(m[1].replace(/^\/+/, ""));
}

const initialLoadSet = new Set();
const visitedKeys = new Set();

function visitManifestEntry(entry) {
  if (!entry) return;
  if (typeof entry.file === "string") {
    initialLoadSet.add(entry.file);
  }
  if (Array.isArray(entry.css)) {
    for (const cssRel of entry.css) {
      initialLoadSet.add(cssRel);
    }
  }
  if (Array.isArray(entry.imports)) {
    for (const impKey of entry.imports) {
      if (visitedKeys.has(impKey)) continue;
      visitedKeys.add(impKey);
      visitManifestEntry(manifest[impKey]);
    }
  }
}

for (const relPath of entryAssetPaths) {
  initialLoadSet.add(relPath);
  const entry = byFile.get(relPath);
  if (entry) {
    visitManifestEntry(entry);
  }
}

const initialLoadFiles = [...initialLoadSet].sort();
let initialLoadGzip = 0;
for (const relPath of initialLoadFiles) {
  if (gzipByRelPath.has(relPath)) {
    initialLoadGzip += gzipByRelPath.get(relPath);
  } else {
    const abs = path.join(distDir, relPath);
    if (!fs.existsSync(abs)) {
      violations.push(`INITIAL_LOAD missing asset on disk: ${relPath}`);
    } else {
      initialLoadGzip += zlib.gzipSync(fs.readFileSync(abs), { level: 9 }).length;
    }
  }
}

if (initialLoadFiles.length === 0) {
  violations.push("INITIAL_LOAD: no module scripts or stylesheets found in dist/index.html");
}

const initialLoadGzipKiB = initialLoadGzip / 1024;
if (initialLoadGzipKiB > BUDGETS_KIB_GZIP.initialLoadGzipMax) {
  violations.push(
    `INITIAL LOAD gzip bundle: ${initialLoadGzipKiB.toFixed(2)} KiB > ${BUDGETS_KIB_GZIP.initialLoadGzipMax} KiB limit`
  );
}

const lazyGzipKiB = lazyGzip / 1024;
if (lazyGzipKiB > BUDGETS_KIB_GZIP.lazyTotalGzipMax) {
  violations.push(
    `LAZY CHUNKS gzip bundle: ${lazyGzipKiB.toFixed(2)} KiB > ${BUDGETS_KIB_GZIP.lazyTotalGzipMax} KiB limit`
  );
}

const totalGzipKiB = totalGzip / 1024;
const totalRawKiB = totalRaw / 1024;

console.log("=== prompt2aws Frontend Bundle Budget Report ===");
for (const r of rows) {
  console.log(
    `  [${r.role.padEnd(12)}] ${r.file.padEnd(36)} raw=${r.rawKiB.padStart(7)} KiB | gzip=${r.gzKiB.padStart(6)} KiB (max ${r.limitKiB} KiB)`
  );
}
console.log(`  INITIAL_LOAD_FILES: ${initialLoadFiles.join(", ")}`);
console.log(
  `  INITIAL LOAD: ${initialLoadGzipKiB.toFixed(2)} KiB (max ${BUDGETS_KIB_GZIP.initialLoadGzipMax} KiB)`
);
console.log(
  `  LAZY CHUNKS:  ${lazyGzipKiB.toFixed(2)} KiB (max ${BUDGETS_KIB_GZIP.lazyTotalGzipMax} KiB)`
);
console.log(
  `  TOTAL: raw=${totalRawKiB.toFixed(2)} KiB | gzip=${totalGzipKiB.toFixed(2)} KiB`
);

if (violations.length > 0) {
  console.error("\nBUNDLE BUDGET FAILED:");
  for (const v of violations) console.error(`  - ${v}`);
  process.exit(1);
}
console.log("BUNDLE_BUDGET_PASSED");
