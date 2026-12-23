// The main webview's screen. The window's chrome is the tab strip (`tabs.ts`); under it the active tab's kind decides what is
// drawn: Home (the applications grid, `home.ts`), the Browser application (its bar of back, forward, reload and an address field,
// and its start page, `dial.ts`, until the first navigation), or nothing for a site application (its page webview fills the area).
// The bar only asks the Rust side to act on the page webview and shows the address that side reports; there is no history list,
// bookmark, download or password store.
// Loaded by `main.ts` for every window but the splash; the tokens are imported there, for both.
import "./styles.css";
import "./dial.css";
import { invoke } from "@tauri-apps/api/core";
import { emitTo, listen } from "@tauri-apps/api/event";
import { setDialShown, startDial } from "./dial";
import { setHomeShown, startHome } from "./home";
import { showLock } from "./lock-screen";
import { startTabs, type TabInfo, type TabsView } from "./tabs";
import { NEXT, startTheme, type Choice } from "./theme";
import { inWords, onTechnical } from "./errors";

const address = document.getElementById("address") as HTMLInputElement;
const error = document.getElementById("error") as HTMLParagraphElement;

// `/debug` belongs to the panel, another webview: the technical text of an error told here is kept there.
onTechnical((text) => void emitTo("lumi", "technical-text", text).catch(() => undefined));

function show(message: string | null): void {
  error.hidden = message === null;
  error.textContent = message ?? "";
}

async function act(command: string, args?: Record<string, unknown>): Promise<void> {
  try {
    await invoke(command, args);
    show(null);
  } catch (e) {
    show(inWords(e));
  }
}

document.getElementById("go")!.addEventListener("submit", (ev) => {
  ev.preventDefault();
  void act("browser_go", { address: address.value });
});
// Inside the Browser tab only, the home control means "the browser's start page"; a tab returns to Home by being closed.
document.getElementById("home")!.addEventListener("click", () => void act("browser_start"));
document.getElementById("back")!.addEventListener("click", () => void act("browser_back"));
document.getElementById("forward")!.addEventListener("click", () => void act("browser_forward"));
document.getElementById("reload")!.addEventListener("click", () => void act("browser_reload"));

const bar = document.getElementById("bar") as HTMLElement;
/** The active tab; the address field shows its address, and is empty at Home and while a Browser tab shows its start page. */
let current: TabInfo | null = null;

function shownAddress(): string {
  if (!current || current.kind !== "browser" || current.start || current.url === "about:blank") return "";
  return current.url;
}

function showTab(view: TabsView): void {
  current = view.tabs.find((t) => t.id === view.active) ?? null;
  const kind = current?.kind ?? "home";
  document.body.dataset.kind = kind;
  setHomeShown(kind === "home");
  bar.hidden = kind !== "browser";
  setDialShown(kind === "browser" && current?.start === true);
  // A locked account's page has no area: the lock panel stands in the page area, with the PIN box (`lock-screen.ts`).
  showLock(current);
  if (document.activeElement !== address) address.value = shownAddress();
}

void listen<string>("browser-url", (ev) => {
  // The Rust side announces the active tab's address; the tab's own record (`tabs-changed`) follows with the same one.
  if (current && current.kind === "browser" && !current.start && document.activeElement !== address) {
    address.value = ev.payload === "about:blank" ? "" : ev.payload;
  }
});
void startHome(show).catch((e) => show(inWords(e)));
void startTabs(showTab, show);
// The ready handshake (`spec/04-startup.md` R-4.2): the start page's first read has been made, so the bar's screen is
// mounted; the Rust side now shows this window and closes the splash (`src-tauri/src/splash.rs`). A failure is not
// reported here: the shell's own 8 second timer shows the window if this call never arrives.
void startDial()
  .then(() => invoke("app_ready"))
  .catch(() => undefined);

// The theme control (spec/13 R-13.46): one button on the host's own surface, never in the panel's header. It cycles system, light, dark;
// its accessible name says the current value and what a press does. The change is the person's own press, applied by the Rust side
// directly (README, "Light and dark": a distance from R-13.46 pending Q-13.21).
const themeButton = document.getElementById("theme") as HTMLButtonElement;
const GLYPH: Record<Choice, string> = { system: "◐", light: "☀", dark: "☾" };
let choice: Choice = "system";
function showTheme(c: Choice): void {
  choice = c;
  themeButton.textContent = GLYPH[c];
  const label = `Theme: ${c}. Press to switch to ${NEXT[c]}.`;
  themeButton.setAttribute("aria-label", label);
  themeButton.title = label;
}
showTheme(choice);
themeButton.addEventListener("click", () => void act("theme_set", { value: NEXT[choice] }));
void startTheme((state) => showTheme(state.choice));
