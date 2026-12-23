// Home: the installed applications as a grid of tiles, the browser first (`src-tauri/src/apps.rs`). A tile opens its application in
// the active tab. Names are text, never markup; a local brand image is used where available, otherwise the tile shows an initial.
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

import { appIcon, builtInMarks, followIcons } from "./icons";
import { inWords } from "./errors";

/** A tile's mark: the application's icon (`icons.ts`), or its initial while it has none. */
function drawMark(mark: HTMLElement, app: AppInfo): void {
  const icon = appIcon(app.id);
  mark.replaceChildren();
  mark.className = "apps__mark";
  if (!icon) {
    mark.textContent = app.name.charAt(0).toUpperCase();
    return;
  }
  mark.classList.add("apps__mark--official");
  if (icon.shipped && app.id in builtInMarks) mark.classList.add("apps__mark--builtin");
  if (app.id === "x") mark.classList.add("apps__mark--x");
  const image = el("img", "apps__official-icon");
  image.src = icon.src;
  image.alt = "";
  image.setAttribute("aria-hidden", "true");
  mark.append(image);
}

/** The start's long work (`src-tauri/src/first_start.rs`): a word, with its counts or its reason. */
type Work =
  | { state: "pending" | "running" | "not-needed" }
  | { state: "done"; brought: number; problems: number }
  | { state: "failed"; reason: string };
/** The event `first-start` and the answer of `first_start_status`. */
type FirstStart = { vault: Work };

function over(w: Work): boolean {
  return w.state !== "pending" && w.state !== "running";
}

/** What Home says while the work runs, in plain words. `null` once it is over. */
function workingLine(s: FirstStart): string | null {
  if (!over(s.vault)) return "Starting: preparing this application's own vault. The applications can be opened meanwhile.";
  return null;
}

type AppInfo = { id: string; name: string; kind: "browser" | "site"; category: string };

/** `ready_vault_status` (`src-tauri/src/first_start.rs`, passing on `vault_status` of `src-tauri/src/vault/mod.rs`): counts and outcome words only, never a title, a user name or a value. */
type VaultImport = { source: string; outcome: "imported" | "already" | "no-donor" | "needs-hello" | "failed"; entries: number; detail: string | null };
/** Whether the recovery document in Documents opens this vault (`src-tauri/src/vault/recovery.rs`); two words, never a word of the phrase. */
type RecoveryState = { document: "found" | "missing" | "unreadable"; matches: boolean | null };
/** `message` is the app's own sentence when the vault's file is here and the key that opens it is not (`src-tauri/src/vault/mod.rs`, `LOCKED`). */
type VaultStatus = { present: boolean; entries: number; imports: VaultImport[]; recovery: RecoveryState; message?: string };
/** `identity_status` (`src-tauri/src/identity.rs`): `home` is the line a development build shows about its data; absent in the released one. */
type Identity = { identifier: string; kind: string; data: string | null; local: string | null; home: string | null };

/** The recovery words' state as the status line says it. */
function recoveryWord(r: RecoveryState): string {
  if (r.document === "missing") return "not saved";
  if (r.document === "unreadable") return "file in Documents unreadable";
  if (r.matches === true) return "saved in Documents, verified";
  if (r.matches === false) return "saved in Documents, NOT matching this vault";
  return "saved in Documents, not checked";
}

/** The one line under the grid: `Vault: 14 entries · Recovery words: not saved`. What each import brought is in `/vault` status. */
function vaultLine(status: VaultStatus): string {
  if (!status.present) return status.message ?? "Vault: unavailable";
  const count = `${status.entries} ${status.entries === 1 ? "entry" : "entries"}`;
  return ["Vault: " + count, "Recovery words: " + recoveryWord(status.recovery)].join(" · ");
}

/** Where Home keeps the category last chosen. */
const CATEGORY_KEY = "casement.home.category";
const root = document.getElementById("apps") as HTMLElement;

function el<K extends keyof HTMLElementTagNameMap>(tag: K, className?: string, text?: string): HTMLElementTagNameMap[K] {
  const node = document.createElement(tag);
  if (className) node.className = className;
  if (text !== undefined) node.textContent = text;
  return node;
}

/** Whether Home is drawn: it is, while the active tab holds no application. */
export function setHomeShown(shown: boolean): void {
  root.hidden = !shown;
}

/** The button that asks for the recovery words once; `box` holds it. The words are never logged, stored or copied. */
function wordsButton(box: HTMLElement, onError: (message: string) => void): HTMLButtonElement {
  const button = el("button", "apps__words-button", "Show the 24 recovery words (shown once)");
  button.type = "button";
  button.addEventListener("click", () => {
    button.disabled = true;
    invoke<string[] | null>("ready_vault_recovery_words_once")
      .then((got) => {
        if (!got) {
          box.replaceChildren(el("p", "apps__vault", "The recovery words were already shown or this vault was created in an earlier run."));
          return;
        }
        showWords(got, () => box.replaceChildren());
      })
      .catch((e) => {
        button.disabled = false;
        onError(inWords(e));
      });
  });
  return button;
}

/** Draws the words in a modal dialog; closing it wipes the list and every reference to the words. */
function showWords(words: string[], done: () => void): void {
  const dialog = el("dialog", "apps__dialog");
  const list = el("ol", "apps__dialog-list");
  for (const w of words) list.append(el("li", undefined, w));
  const ok = el("button", "apps__words-button", "I wrote them down");
  ok.type = "button";
  ok.addEventListener("click", () => {
    list.replaceChildren();
    for (let i = 0; i < words.length; i++) words[i] = "";
    words.length = 0;
    dialog.close();
    dialog.remove();
    done();
  });
  dialog.addEventListener("cancel", (e) => e.preventDefault());
  dialog.append(
    el("p", undefined, "Write these 24 words down and keep them off this computer. They are the only way to recover the vault if this Windows account's key is lost. They are shown once and are not stored."),
    list,
    ok,
  );
  document.body.append(dialog);
  dialog.showModal();
}

/** Draws the grid from the catalogue; `onError` hears a refusal of `app_open`. */
export async function startHome(onError: (message: string) => void): Promise<void> {
  const apps = await invoke<AppInfo[]>("app_list");
  const title = el("h1", "apps__title", "Applications");
  const categoryBar = el("div", "apps__categories");
  categoryBar.setAttribute("aria-label", "App categories");
  const names: Record<string, string> = {
    all: "All", browser: "Browser", social: "Social", work: "Work", ai: "AI", cloud: "Cloud",
    finance: "Finance", banking: "Banking", jobs: "Job boards", media: "Media", search: "Search", government: "Government", business: "Business", consumer: "Consumer", news: "News", messaging: "Messaging",
  };
  // One category at a time, larger tiles over the whole width (operator, 2026-12-04: "estíralo más para que ocupe más
  // espacio de la pantalla y que sea por categorías. No necesitan estar todos visibles. Para eso tienes las categorías
  // arriba"). Home opens on the category last chosen, kept in this window's storage, else Work; a category with no
  // application is not offered; "All" stays, last.
  const order = ["work", "social", "ai", "browser", "jobs", "banking", "finance", "cloud", "media", "search", "government", "business", "consumer", "news", "messaging"];
  const count = (category: string) => apps.filter((a) => a.category === category).length;
  const offered = [...order.filter((c) => count(c) > 0), ...[...new Set(apps.map((a) => a.category))].filter((c) => !order.includes(c)), "all"];
  const kept = (() => {
    try {
      return localStorage.getItem(CATEGORY_KEY);
    } catch {
      return null;
    }
  })();
  let selectedCategory = kept && offered.includes(kept) ? kept : offered[0];
  const items = new Map<string, HTMLLIElement>();
  const filters = new Map<string, HTMLButtonElement>();
  const show = (category: string) => {
    selectedCategory = category;
    try {
      localStorage.setItem(CATEGORY_KEY, category);
    } catch {
      // Storage refused: Home still shows the category, it only forgets it on the next start.
    }
    for (const [key, filter] of filters) filter.setAttribute("aria-pressed", String(key === category));
    for (const [id, item] of items) {
      const app = apps.find((candidate) => candidate.id === id);
      item.hidden = category !== "all" && app?.category !== category;
    }
  };
  for (const category of offered) {
    const label = `${names[category] ?? category} ${category === "all" ? apps.length : count(category)}`;
    const button = el("button", "apps__category", label) as HTMLButtonElement;
    button.type = "button";
    button.setAttribute("aria-pressed", String(category === selectedCategory));
    button.addEventListener("click", () => show(category));
    filters.set(category, button);
    categoryBar.append(button);
  }
  const grid = el("ul", "apps__grid");
  const marks = new Map<string, { mark: HTMLElement; app: AppInfo }>();
  // An icon a page gave after Home was drawn replaces that tile's letter.
  void followIcons(() => {
    for (const { mark, app } of marks.values()) drawMark(mark, app);
  });
  for (const app of apps) {
    const tile = el("button", "apps__tile");
    tile.type = "button";
    tile.setAttribute("aria-label", `Open ${app.name}`);
    const mark = el("span", "apps__mark");
    drawMark(mark, app);
    marks.set(app.id, { mark, app });
    tile.append(mark, el("span", "apps__name", app.name));
    tile.addEventListener("click", () => {
      invoke("app_open", { id: app.id }).catch((e) => onError(inWords(e)));
    });
    const item = el("li");
    item.dataset.category = app.category;
    item.append(tile);
    grid.append(item);
    items.set(app.id, item);
    item.hidden = selectedCategory !== "all" && app.category !== selectedCategory;
  }
  const vault = el("p", "apps__vault", "Vault: …");
  const words = el("div", "apps__words");
  // Which data this build keeps: a development build says so, always; the released one shows nothing.
  const data = el("p", "apps__vault", "");
  root.replaceChildren(title, categoryBar, grid, vault, data, words);
  invoke<Identity>("identity_status")
    .then((identity) => {
      data.textContent = identity.home ?? "";
    })
    .catch(() => {
      data.textContent = "";
    });

  // The vault's line is read once, when the vault's work is over; a later event does not read it again.
  let vaultRead = false;
  /** Draws what the start's work says now. Text only, set with `textContent`. */
  function apply(state: FirstStart): void {
    const working = workingLine(state);
    if (working !== null) {
      vault.textContent = working;
      return;
    }
    if (state.vault.state === "failed") {
      // The vault's own sentence about a file without its key is shown as it is; any other reason goes in the usual frame.
      vault.textContent = state.vault.reason.startsWith("The vault is locked:") ? state.vault.reason : `Vault: unavailable (${state.vault.reason})`;
      return;
    }
    if (vaultRead) return;
    vaultRead = true;
    // A refusal leaves a plain word, never an error text from the host.
    invoke<VaultStatus>("ready_vault_status")
      .then((status) => {
        vault.textContent = vaultLine(status);
        // The once-only words are offered only when the document is missing; otherwise the button is not drawn at all.
        if (status.present && status.recovery.document === "missing") words.append(wordsButton(words, onError));
      })
      .catch(() => {
        vaultRead = false;
        vault.textContent = "Vault: unavailable";
      });
  }

  // The listener first, then the question: a change between the two is heard, and the later of the two answers wins because each
  // carries the whole state.
  await listen<FirstStart>("first-start", (ev) => apply(ev.payload));
  await invoke<FirstStart>("first_start_status")
    .then(apply)
    .catch(() => {
      vault.textContent = "Vault: unavailable";
    });
}
