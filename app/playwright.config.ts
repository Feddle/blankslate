import { createServer } from "node:net";
import { defineConfig } from "@playwright/test";

// A free port per run so two worktrees can run verify in parallel. Workers re-import this file,
// so the choice is stored in the environment, which they inherit.
async function freePort(): Promise<number> {
  return new Promise((resolve, reject) => {
    const server = createServer();
    server.once("error", reject);
    server.listen(0, "127.0.0.1", () => {
      const address = server.address();
      server.close(() => (typeof address === "object" && address ? resolve(address.port) : reject(new Error("no port"))));
    });
  });
}

process.env["BLANKSLATE_E2E_PORT"] ??= String(await freePort());
const port = process.env["BLANKSLATE_E2E_PORT"];

export default defineConfig({
  testDir: "./e2e",
  outputDir: "./test-results",
  reporter: [["list"]],
  use: { baseURL: `http://127.0.0.1:${port}` },
  projects: [{ name: "chromium", use: { browserName: "chromium" } }],
  webServer: {
    command: `bun run preview -- --host 127.0.0.1 --port ${port} --strictPort`,
    url: `http://127.0.0.1:${port}`,
    reuseExistingServer: false,
  },
});
