import { defineConfig } from "vite";
import { fileURLToPath } from "node:url";
import process from "node:process";
const host = process.env.TAURI_DEV_HOST;
// The library's stylesheets are read from its folder, two levels above this one (see src/lumi.tsx).
const library = fileURLToPath(new URL("../..", import.meta.url));
// The library packages are read from their source folders, never from the copies pnpm makes in node_modules: Vite does
// not watch node_modules, so a change of the library was not seen until a restart (found 2026-11-19).
const source = (pkg: string) => fileURLToPath(new URL(`./shared/specs/lumi/core/web/${pkg}/src/index.ts`, import.meta.url));

// Two pages: index.html is the browser's bar (main webview); lumi.html is the panel (its own webview, see src-tauri/src/lib.rs).
export default defineConfig(() => ({
  clearScreen: false,
  // The library's panel ships as `.tsx` source written for the automatic JSX runtime (no `import React`). Vite's
  // pre-bundling and its esbuild transform default to the classic runtime, which calls `React.createElement` and fails
  // with "React is not defined" when the panel mounts; both are set to the automatic runtime.
  esbuild: { jsx: "automatic" },
  // The library packages are not pre-bundled: a pre-bundle is cached and kept across a change of the library, so the
  // panel ran its old code after a change (found 2026-11-19: the team events were not drawn). They are served as source.
  optimizeDeps: { esbuildOptions: { jsx: "automatic" }, exclude: ["lumi", "panel", "tokens"], include: ["react", "react-dom/client", "react/jsx-dev-runtime", "react/jsx-runtime"] },
  // Served as source, the library imported React's CommonJS file raw, because the page itself never imports `react` and
  // so it was not pre-bundled; a browser cannot run that file (found 2026-11-19: the panel drew nothing). React is listed in
  // `include` and deduplicated, one pre-bundled React for the whole page.
  resolve: { dedupe: ["react", "react-dom"], alias: { lumi: source("lumi"), panel: source("panel"), tokens: source("tokens") } },
  build: {
    rollupOptions: {
      input: {
        index: fileURLToPath(new URL("index.html", import.meta.url)),
        lumi: fileURLToPath(new URL("lumi.html", import.meta.url)),
        "vault-form": fileURLToPath(new URL("vault-form.html", import.meta.url)),
      },
    },
  },
  server: {
    port: 1440,
    strictPort: true,
    host: host || false,
    hmr: host ? { protocol: "ws", host, port: 1441 } : undefined,
    // Cargo's workspace-level target directory contains transient Windows executables; watching them
    // can fail with EBUSY and bring down the frontend server before Tauri opens.
    watch: { ignored: ["**/src-tauri/**", "**/target/**"] },
    fs: { allow: [".", library] },
  },
}));
