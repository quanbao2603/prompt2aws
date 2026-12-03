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
const candidates = [
  ...(process.env.P2A_SERVER_BIN ? [process.env.P2A_SERVER_BIN] : []),
  path.join(repoRoot, "target", "debug", `prompt2aws-server${ext}`),
  path.join(repoRoot, "target", "release", `prompt2aws-server${ext}`)
];
const binary = candidates.find((p) => fs.existsSync(p));
if (!binary) {
  console.error(
    `prompt2aws-server binary not found. Run "cargo build -p prompt2aws-server" first.\nChecked:\n${candidates.join("\n")}`
  );
  process.exit(1);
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

function cleanup(signal) {
  if (!child.killed) {
    child.kill();
  }
  try {
    fs.rmSync(tmpDir, { recursive: true, force: true });
  } catch {
    // Best-effort cleanup on Windows file handles.
  }
  process.exit(signal === "SIGINT" || signal === "SIGTERM" ? 0 : 1);
}

process.on("SIGINT", () => cleanup("SIGINT"));
process.on("SIGTERM", () => cleanup("SIGTERM"));
child.on("exit", (code) => {
  try {
    fs.rmSync(tmpDir, { recursive: true, force: true });
  } catch {
    // Ignore cleanup race.
  }
  process.exit(code ?? 0);
});
