// Light and dark, the person's choice (`spec/13` section 4.4, R-13.45 to R-13.48), seen from a window's page. The choice is kept by the Rust
// side (`src-tauri/src/theme.rs`); every page that draws the host's own surfaces (the bar and the start page, the panel, the splash) asks it
// once at start and then listens to the one event `theme-changed`. `system` sets no attribute: the shared tokens follow the operating system's
// `prefers-color-scheme` by themselves, live, and light where it reports none. `light` and `dark` set `data-lumi-theme` on the root, which the
// Rust side's first-paint script has already done before the first frame.
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

export type Choice = "system" | "light" | "dark";
export interface ThemeState {
  choice: Choice;
  mode: "light" | "dark";
}

/** The bar's control cycles in this order. */
export const NEXT: Record<Choice, Choice> = { system: "light", light: "dark", dark: "system" };

/** Sets the root attribute for an explicit choice and removes it for `system`. */
export function applyChoice(choice: Choice): void {
  const root = document.documentElement;
  if (choice === "system") root.removeAttribute("data-lumi-theme");
  else root.setAttribute("data-lumi-theme", choice);
}

/** Reads the choice, applies it, and applies and reports every later change. A plain browser has no host: the page stays on `system`. */
export async function startTheme(onChange?: (state: ThemeState) => void): Promise<void> {
  const show = (state: ThemeState) => {
    applyChoice(state.choice);
    onChange?.(state);
  };
  try {
    await listen<ThemeState>("theme-changed", (ev) => show(ev.payload));
    show(await invoke<ThemeState>("theme_get"));
  } catch {
    // No host to ask: the tokens follow the operating system.
  }
}
