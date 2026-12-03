import fs from "node:fs";
import path from "node:path";
import zlib from "node:zlib";
import { fileURLToPath } from "node:url";

const here = path.dirname(fileURLToPath(import.meta.url));
const distDir = path.resolve(here, "..", "dist");
const assetsDir = path.join(distDir, "assets");

const BUDGETS_KIB_GZIP = {
  appCoreMax: 30,
  lazyChunkMax: 15,
  singleVendorChunkMax: 100,
  totalGzipMax: 250
};

if (!fs.existsSync(assetsDir)) {
  console.error(`dist/assets not found at ${assetsDir}. Run "npm run build" first.`);
  process.exit(1);
}

const files = fs
  .readdirSync(assetsDir)
  .filter((f) => f.endsWith(".js") || f.endsWith(".css"))
  .sort();

let totalGzip = 0;
let totalRaw = 0;
const violations = [];
const rows = [];

for (const file of files) {
  const full = path.join(assetsDir, file);
  const raw = fs.readFileSync(full);
  const gz = zlib.gzipSync(raw, { level: 9 });
  const rawKiB = raw.length / 1024;
  const gzKiB = gz.length / 1024;
  totalRaw += raw.length;
  totalGzip += gz.length;

  let role = "chunk";
  let limit = BUDGETS_KIB_GZIP.singleVendorChunkMax;
  if (file.startsWith("index-") && file.endsWith(".js")) {
    role = "app-core";
    limit = BUDGETS_KIB_GZIP.appCoreMax;
  } else if (
    file.startsWith("WorkbenchViews-") ||
    file.startsWith("GovernanceViews-") ||
    file.startsWith("VersionHistoryModal-") ||
    file.startsWith("PropertiesPanel-")
  ) {
    role = "lazy-chunk";
    limit = BUDGETS_KIB_GZIP.lazyChunkMax;
  } else if (file.endsWith(".css")) {
    role = "styles";
    limit = 25;
  } else {
    role = "vendor-chunk";
    limit = BUDGETS_KIB_GZIP.singleVendorChunkMax;
  }

  if (gzKiB > limit) {
    violations.push(`${file} (${role}): ${gzKiB.toFixed(2)} KiB gzip > ${limit} KiB limit`);
  }
  rows.push({ file, role, rawKiB: rawKiB.toFixed(2), gzKiB: gzKiB.toFixed(2), limitKiB: limit });
}

const totalGzipKiB = totalGzip / 1024;
const totalRawKiB = totalRaw / 1024;
if (totalGzipKiB > BUDGETS_KIB_GZIP.totalGzipMax) {
  violations.push(
    `TOTAL gzip bundle: ${totalGzipKiB.toFixed(2)} KiB > ${BUDGETS_KIB_GZIP.totalGzipMax} KiB limit`
  );
}

console.log("=== prompt2aws Frontend Bundle Budget Report ===");
for (const r of rows) {
  console.log(
    `  [${r.role.padEnd(12)}] ${r.file.padEnd(36)} raw=${r.rawKiB.padStart(7)} KiB | gzip=${r.gzKiB.padStart(6)} KiB (max ${r.limitKiB} KiB)`
  );
}
console.log(
  `  TOTAL: raw=${totalRawKiB.toFixed(2)} KiB | gzip=${totalGzipKiB.toFixed(2)} KiB (max ${BUDGETS_KIB_GZIP.totalGzipMax} KiB)`
);

if (violations.length > 0) {
  console.error("\nBUNDLE BUDGET FAILED:");
  for (const v of violations) console.error(`  - ${v}`);
  process.exit(1);
}
console.log("BUNDLE_BUDGET_PASSED");
