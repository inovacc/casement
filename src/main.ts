// The entry of both windows of the example: the window's label decides what is drawn (`src-tauri/tauri.conf.json`).
// `splashscreen` is the startup splash (`splash.ts`); every other window is the browser's bar (`bar.ts`). Each is loaded
// on demand, so the splash never pays for the bar's code. The tokens are shared and stay here.
import "../shared/specs/lumi/core/web/tokens/src/tokens.scss";
import { getCurrentWindow } from "@tauri-apps/api/window";

function windowLabel(): string {
  try {
    return getCurrentWindow().label;
  } catch {
    // A plain browser has no Tauri window: it shows the bar.
    return "main";
  }
}

void (windowLabel() === "splashscreen" ? import("./splash") : import("./bar"));
