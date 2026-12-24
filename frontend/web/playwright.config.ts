import { defineConfig } from "@playwright/test";

export default defineConfig({
  testDir: "./e2e",
  timeout: process.env.CI ? 90_000 : 60_000,
  expect: {
    timeout: 10_000
  },
  fullyParallel: false,
  workers: 1,
  retries: process.env.CI ? 1 : 0,
  reporter: [["list"]],
  use: {
    baseURL: "http://127.0.0.1:47899",
    trace: "retain-on-failure",
    acceptDownloads: true,
    viewport: { width: 1440, height: 900 },
    ...(process.env.CI ? {} : { channel: "chrome" })
  },
  webServer: {
    command: "node ./e2e/start-server.mjs",
    url: "http://127.0.0.1:47899/",
    reuseExistingServer: false,
    timeout: 30_000
  }
});
