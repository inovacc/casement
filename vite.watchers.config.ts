import { defineConfig } from "vite";
import { fileURLToPath } from "node:url";

// The permission watchers of the page webview (PROPOSED, spec/26 section 27.4, H-168): one script, `watchers.js`, written to
// `src-tauri/watchers-dist/` (not committed, H-163) and embedded by `src-tauri/src/watchers.rs`, which wraps it in a function and
// injects it before the page's scripts. Run by `pnpm build:watchers`.
export default defineConfig({
  clearScreen: false,
  publicDir: false,
  build: {
    outDir: fileURLToPath(new URL("src-tauri/watchers-dist", import.meta.url)),
    emptyOutDir: true,
    target: "es2020",
    minify: true,
    lib: {
      entry: fileURLToPath(new URL("src/watchers-boot.ts", import.meta.url)),
      name: "LumiWatchersBoot",
      formats: ["iife"],
      fileName: () => "watchers.js",
    },
  },
});
