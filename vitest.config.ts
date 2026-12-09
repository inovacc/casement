import { defineConfig } from "vitest/config";
import { fileURLToPath } from "node:url";

// The tests of this repository's own front end and of its packs' scripts (docs/designs/packs-and-page-scripts.md,
// "The script's test harness"). It does not import vite.config.ts: only the three aliases `src/` needs are repeated,
// and the explicit `include` keeps the library's own tests under `shared/` out of the run.
const source = (pkg: string) => fileURLToPath(new URL(`./shared/specs/lumi/core/web/${pkg}/src/index.ts`, import.meta.url));

export default defineConfig({
  esbuild: { jsx: "automatic" },
  resolve: { alias: { lumi: source("lumi"), panel: source("panel"), tokens: source("tokens") } },
  test: {
    environment: "jsdom",
    // A pack's composed text first tests the document it is in against the pack's patterns (SP-B R-8): the test
    // document stands on an address the pack reads. A test that wants another address moves there itself.
    environmentOptions: { jsdom: { url: "https://www.linkedin.com/jobs/" } },
    include: ["packs-tests/**/*.test.ts", "src/**/*.test.ts"],
  },
});
