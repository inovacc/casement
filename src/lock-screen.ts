// The lock panel: drawn in the page area of the main window while the active tab's account is locked behind the PIN
// (docs/BACKLOG.md B-111, slice S3; `src-tauri/src/lock.rs`). The tab's page webview has no area then (`layout` sizes it 0 by 0), so
// the main webview under it shows this: the application's name and the account's name (the tab's title, which is only those two),
// and one PIN box. The box goes straight to `lock_unlock` and nowhere else; it is emptied after every try, and only "Unlock" and the
// error words are shown. Text is set as text, never as markup.
import { invoke } from "@tauri-apps/api/core";
import type { TabInfo } from "./tabs";
import { inWords } from "./errors";

function el<K extends keyof HTMLElementTagNameMap>(tag: K, className?: string, text?: string): HTMLElementTagNameMap[K] {
  const node = document.createElement(tag);
  if (className) node.className = className;
  if (text !== undefined) node.textContent = text;
  return node;
}

const root = el("main", "lock");
root.id = "lock";
root.hidden = true;
root.setAttribute("aria-label", "Locked");
const heading = el("h1", "lock__title");
const sentence = el("p", "lock__text", "This application is locked. Type your PIN to open it.");
const form = el("form", "lock__form");
form.autocomplete = "off";
const box = el("input", "lock__pin");
box.type = "password";
box.inputMode = "numeric";
box.autocomplete = "off";
box.setAttribute("aria-label", "PIN");
const button = el("button", "lock__button", "Unlock");
button.type = "submit";
const message = el("p", "lock__message");
message.setAttribute("role", "alert");
message.hidden = true;
form.append(box, button);
root.append(heading, sentence, form, message);
document.body.append(root);

/** The tab the panel is for: unlocking names its application and account. */
let shown: { id: number; app: string | null; account: string | null } | null = null;

function say(text: string | null): void {
  message.hidden = text === null;
  message.textContent = text ?? "";
}

form.addEventListener("submit", (ev) => {
  ev.preventDefault();
  const tab = shown;
  const typed = box.value;
  box.value = "";
  if (!tab || !tab.app) return;
  if (!typed) {
    say("Type the PIN.");
    return;
  }
  button.disabled = true;
  invoke<string>("lock_unlock", { application: tab.app, account: tab.account, pin: typed })
    .then(() => say(null))
    .catch((e) => say(inWords(e)))
    .finally(() => {
      button.disabled = false;
      box.focus();
    });
});

/** Shows the panel for the active tab when its account is locked, hides it otherwise. Called with every state of the tabs. */
export function showLock(tab: TabInfo | null): void {
  if (!tab || !tab.locked) {
    root.hidden = true;
    shown = null;
    box.value = "";
    say(null);
    return;
  }
  const changed = shown === null || shown.id !== tab.id || shown.app !== tab.app || shown.account !== tab.account;
  shown = { id: tab.id, app: tab.app, account: tab.account };
  heading.textContent = tab.title;
  root.hidden = false;
  if (changed) {
    box.value = "";
    say(null);
    box.focus();
  }
}
