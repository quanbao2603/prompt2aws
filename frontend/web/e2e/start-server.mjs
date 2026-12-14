import { spawn } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

const here = path.dirname(fileURLToPath(import.meta.url));
const webDir = path.resolve(here, "..");
const repoRoot = path.resolve(webDir, "..", "..");
const distDir = path.join(webDir, "dist");

if (!fs.existsSync(path.join(distDir, "index.html"))) {
  console.error(`frontend/web/dist/index.html missing. Run "npm run build" first.`);
  process.exit(1);
}

const ext = process.platform === "win32" ? ".exe" : "";
const envServerBin = process.env.P2A_SERVER_BIN?.trim();
let binary;
if (envServerBin) {
  if (!fs.existsSync(envServerBin)) {
    console.error(`prompt2aws-server binary from P2A_SERVER_BIN not found: ${envServerBin}`);
    process.exit(1);
  }
  binary = envServerBin;
  console.info(`[e2e-server] resolved prompt2aws-server (P2A_SERVER_BIN): ${binary}`);
} else {
  const rawTargetDir = process.env.CARGO_TARGET_DIR?.trim();
  const cargoTargetDir = rawTargetDir
    ? path.isAbsolute(rawTargetDir)
      ? rawTargetDir
      : path.resolve(repoRoot, rawTargetDir)
    : undefined;
  const targetRoots = cargoTargetDir
    ? [cargoTargetDir, path.join(repoRoot, "target")]
    : [path.join(repoRoot, "target")];
  const candidates = Array.from(
    new Set(
      targetRoots.flatMap((targetRoot) => [
        path.join(targetRoot, "debug", `prompt2aws-server${ext}`),
        path.join(targetRoot, "release", `prompt2aws-server${ext}`)
      ])
    )
  );
  binary = candidates.find((p) => fs.existsSync(p));
  if (!binary) {
    console.error(
      `prompt2aws-server binary not found. Run "cargo build -p prompt2aws-server --features mcp-http" first.\nChecked:\n${candidates.join("\n")}`
    );
    process.exit(1);
  }
  const source = cargoTargetDir && binary.startsWith(cargoTargetDir) ? "CARGO_TARGET_DIR" : "repo-target";
  console.info(`[e2e-server] resolved prompt2aws-server (${source}): ${binary}`);
}

const tmpDir = fs.mkdtempSync(path.join(os.tmpdir(), "p2a-e2e-"));
const dbPath = path.join(tmpDir, "empty-e2e.sqlite");
const port = process.env.P2A_E2E_PORT || "47899";

const child = spawn(
  binary,
  [
    "--host",
    "127.0.0.1",
    "--port",
    port,
    "--workspace",
    repoRoot,
    "--db",
    dbPath,
    "--web-dir",
    distDir
  ],
  {
    cwd: repoRoot,
    stdio: "inherit"
  }
);

let cleanedUp = false;
function removeTmpDir() {
  try {
    fs.rmSync(tmpDir, { recursive: true, force: true });
  } catch {
    // Best-effort cleanup on Windows file handles.
  }
}

function cleanup(signal) {
  if (cleanedUp) return;
  cleanedUp = true;
  if (child.exitCode === null && child.signalCode === null && !child.killed) {
    child.kill();
  }
  removeTmpDir();
  process.exit(signal === "SIGINT" || signal === "SIGTERM" ? 0 : 1);
}

process.on("SIGINT", () => cleanup("SIGINT"));
process.on("SIGTERM", () => cleanup("SIGTERM"));
child.on("exit", (code) => {
  if (cleanedUp) return;
  cleanedUp = true;
  removeTmpDir();
  process.exit(code ?? 0);
});
