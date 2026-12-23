// The Browser application's start page: a search box and a grid of shortcut tiles, drawn by the main webview in the area left of
// the panel and below the tab strip and the bar. The page webview carries remote content and has no IPC, so the grid is never a
// page loaded in it; the Rust side (`src-tauri/src/dial.rs`, `tabs.rs`) keeps the list and gives the page webview no area while
// this is shown.
// Plain TypeScript, like the bar. Every title and address is set as text, never as markup.
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { inWords } from "./errors";

type Tile = { id: string; title: string; url: string; site: string };
type Engine = "google" | "bing" | "duckduckgo" | "brave";
type View = { tiles: Tile[]; engine: Engine; grid: number; notice: string | null };
type HomeLayout = { shown: boolean; right: number };

const ENGINES: [Engine, string][] = [
  ["google", "Google"],
  ["bing", "Bing"],
  ["duckduckgo", "DuckDuckGo"],
  ["brave", "Brave"],
];
const GRIDS = [3, 4, 5, 6];

const root = document.getElementById("dial") as HTMLElement;
const report = document.getElementById("error") as HTMLParagraphElement;

let view: View | null = null;
let page = 0;
/** The tile being edited, "new" for the add form, or none. */
let form: string | null = null;
/** The tile whose remove button has been pressed once and waits for the second press. */
let arming: string | null = null;
let dragged: string | null = null;
let over: string | null = null;
/** What the search box holds, kept across the redraws. */
let query = "";

function show(message: string | null): void {
  report.hidden = message === null;
  report.textContent = message ?? "";
}

async function call<T>(command: string, args?: Record<string, unknown>): Promise<T | null> {
  try {
    const out = await invoke<T>(command, args);
    show(null);
    return out;
  } catch (e) {
    show(inWords(e));
    return null;
  }
}

/** A command that returns the new list: the grid is drawn from it. */
async function change(command: string, args: Record<string, unknown>): Promise<boolean> {
  const next = await call<View>(command, args);
  if (next === null) return false;
  view = next;
  draw();
  return true;
}

function el<K extends keyof HTMLElementTagNameMap>(tag: K, className?: string, text?: string): HTMLElementTagNameMap[K] {
  const node = document.createElement(tag);
  if (className) node.className = className;
  if (text !== undefined) node.textContent = text;
  return node;
}

function button(label: string, onClick: () => void, className?: string, aria?: string): HTMLButtonElement {
  const b = el("button", className, label);
  b.type = "button";
  if (aria) b.setAttribute("aria-label", aria);
  b.addEventListener("click", onClick);
  return b;
}

/** The first letter of the site, drawn in a tile in place of an icon. */
const letterOf = (t: Tile): string => (t.site || t.title).charAt(0).toUpperCase() || "·";
const nameOf = (t: Tile): string => t.title || t.site || t.url;

/** The tiles of one page of an N by N grid, `null` for each cell with no tile. */
function cellsOf(tiles: Tile[], grid: number, at: number): (Tile | null)[] {
  const size = grid * grid;
  return Array.from({ length: size }, (_, i) => tiles[at * size + i] ?? null);
}

function pagesOf(count: number, grid: number): number {
  return Math.max(1, Math.ceil(count / (grid * grid)));
}

function searchBox(v: View): HTMLFormElement {
  const f = el("form", "dial__search");
  f.setAttribute("role", "search");
  const engine = el("select");
  engine.setAttribute("aria-label", "Search engine");
  for (const [value, name] of ENGINES) {
    const o = el("option", undefined, name);
    o.value = value;
    o.selected = value === v.engine;
    engine.append(o);
  }
  engine.addEventListener("change", () => void change("dial_settings", { engine: engine.value }));
  const input = el("input");
  input.type = "text";
  input.value = query;
  input.spellcheck = false;
  input.placeholder = "Search the web or type an address";
  input.setAttribute("aria-label", "Search the web or type an address");
  input.addEventListener("input", () => (query = input.value));
  f.append(engine, input, button("Search", () => f.requestSubmit(), "dial__accent"));
  f.addEventListener("submit", (ev) => {
    ev.preventDefault();
    void call("dial_search", { engine: engine.value, query: input.value }).then((ok) => {
      if (ok !== null) query = "";
    });
  });
  return f;
}

function tileForm(v: View): HTMLFormElement {
  const editing = form !== "new" ? v.tiles.find((t) => t.id === form) : undefined;
  const f = el("form", "dial__form");
  f.setAttribute("role", "dialog");
  f.setAttribute("aria-label", editing ? "Edit shortcut" : "Add shortcut");
  const title = el("input");
  title.type = "text";
  title.maxLength = 80;
  title.value = editing?.title ?? "";
  const url = el("input");
  url.type = "text";
  url.spellcheck = false;
  url.placeholder = "https://";
  url.value = editing?.url ?? "";
  const field = (label: string, input: HTMLInputElement) => {
    const l = el("label");
    l.append(el("span", undefined, label), input);
    return l;
  };
  const done = () => {
    form = null;
    draw();
  };
  f.append(
    el("h2", undefined, editing ? "Edit shortcut" : "Add shortcut"),
    field("Title (optional)", title),
    field("Address", url),
    (() => {
      const actions = el("div", "dial__actions");
      actions.append(button("Cancel", done), Object.assign(el("button", "dial__accent", "Save"), { type: "submit" }));
      return actions;
    })(),
  );
  f.addEventListener("keydown", (ev) => ev.key === "Escape" && done());
  f.addEventListener("submit", (ev) => {
    ev.preventDefault();
    const args: Record<string, unknown> = { title: title.value, url: url.value };
    if (editing) args.id = editing.id;
    void change(editing ? "dial_edit" : "dial_add", args).then((ok) => ok && done());
  });
  queueMicrotask(() => (editing ? title : url).focus());
  return f;
}

function cell(v: View, t: Tile, index: number): HTMLLIElement {
  const li = el("li", "dial__cell" + (over === t.id ? " dial__cell--over" : ""));
  li.draggable = true;
  li.addEventListener("dragstart", (ev) => {
    dragged = t.id;
    if (ev.dataTransfer) {
      ev.dataTransfer.effectAllowed = "move";
      ev.dataTransfer.setData("text/plain", t.id);
    }
  });
  li.addEventListener("dragend", () => {
    dragged = null;
    over = null;
    draw();
  });
  li.addEventListener("dragover", (ev) => {
    if (dragged === null) return;
    ev.preventDefault();
    if (over !== t.id) {
      over = t.id;
      li.classList.add("dial__cell--over");
    }
  });
  li.addEventListener("dragleave", () => {
    if (over === t.id) over = null;
    li.classList.remove("dial__cell--over");
  });
  li.addEventListener("drop", (ev) => {
    ev.preventDefault();
    const from = dragged;
    dragged = null;
    over = null;
    if (from === null || from === t.id) return draw();
    const to = v.tiles.findIndex((x) => x.id === t.id);
    void change("dial_move", { id: from, index: to }).then((ok) => ok || draw());
  });

  const open = el("button", "dial__open");
  open.type = "button";
  open.title = t.url;
  open.setAttribute("aria-label", `Open ${nameOf(t)}`);
  const shot = el("span", "dial__shot");
  shot.append(el("span", "dial__letter", letterOf(t)));
  const bar = el("span", "dial__label");
  bar.append(el("span", "dial__badge", letterOf(t)), el("span", "dial__title", t.title || t.site || "Untitled"));
  open.append(shot, bar);
  open.addEventListener("click", () => void call("dial_open", { id: t.id }));
  // Alt+arrows move the tile from the keyboard, as the buttons do.
  open.addEventListener("keydown", (ev) => {
    if (ev.altKey && (ev.key === "ArrowLeft" || ev.key === "ArrowRight")) {
      ev.preventDefault();
      void change("dial_move", { id: t.id, index: index + (ev.key === "ArrowLeft" ? -1 : 1) });
    }
  });

  const name = nameOf(t);
  const actions = el("span", "dial__actions");
  const left = button("◀", () => void change("dial_move", { id: t.id, index: index - 1 }), undefined, `Move ${name} left`);
  left.disabled = index === 0;
  const right = button("▶", () => void change("dial_move", { id: t.id, index: index + 1 }), undefined, `Move ${name} right`);
  right.disabled = index === v.tiles.length - 1;
  const remove = button(
    arming === t.id ? "Remove?" : "✕",
    () => {
      if (arming !== t.id) {
        arming = t.id;
        draw();
        return;
      }
      arming = null;
      void change("dial_remove", { id: t.id });
    },
    arming === t.id ? "dial__danger" : undefined,
    arming === t.id ? `Confirm removing ${name}` : `Remove ${name}`,
  );
  remove.addEventListener("blur", () => {
    if (arming === t.id) {
      arming = null;
      draw();
    }
  });
  actions.append(
    left,
    right,
    button("✎", () => ((form = t.id), draw()), undefined, `Edit ${name}`),
    remove,
  );
  li.append(open, actions);
  return li;
}

function pager(pages: number, current: number): HTMLElement {
  const nav = el("nav", "dial__pager");
  nav.setAttribute("aria-label", "Start page pages");
  const go = (p: number) => {
    page = p;
    draw();
  };
  const prev = button("‹", () => go(current - 1), undefined, "Previous page");
  prev.disabled = current === 0;
  nav.append(prev);
  for (let p = 0; p < pages; p++) {
    const dot = button("●", () => go(p), "dial__dot" + (p === current ? " dial__dot--on" : ""), `Page ${p + 1}`);
    if (p === current) dot.setAttribute("aria-current", "page");
    nav.append(dot);
  }
  const next = button("›", () => go(current + 1), undefined, "Next page");
  next.disabled = current === pages - 1;
  nav.append(next);
  return nav;
}

function draw(): void {
  if (!view) return;
  const v = view;
  const pages = pagesOf(v.tiles.length, v.grid);
  const current = Math.min(page, pages - 1);
  page = current;

  const column = el("div", "dial__column");
  column.style.setProperty("--dial-grid", String(v.grid));

  const top = el("div", "dial__top");
  const size = el("select");
  size.setAttribute("aria-label", "Grid size");
  for (const n of GRIDS) {
    const o = el("option", undefined, `${n} × ${n}`);
    o.value = String(n);
    o.selected = n === v.grid;
    size.append(o);
  }
  size.addEventListener("change", () => void change("dial_settings", { grid: Number(size.value) }));
  top.append(button("Add a site", () => ((form = "new"), draw()), "dial__accent"), size);

  column.append(searchBox(v), top);
  if (v.notice) column.append(el("p", "dial__note", v.notice));
  if (form !== null) column.append(tileForm(v));

  const grid = el("ul", "dial__grid");
  grid.setAttribute("aria-label", "Shortcuts");
  const cells = cellsOf(v.tiles, v.grid, current);
  const firstEmpty = cells.findIndex((c) => c === null);
  cells.forEach((t, i) => {
    if (t === null) {
      const empty = el("li", "dial__cell dial__cell--empty");
      if (i === firstEmpty) empty.append(el("span", "dial__hint", "Add a site to see it here"));
      grid.append(empty);
    } else {
      grid.append(cell(v, t, current * v.grid * v.grid + i));
    }
  });
  column.append(grid);
  if (pages > 1) column.append(pager(pages, current));
  root.replaceChildren(column);
}

function place(l: HomeLayout): void {
  root.style.setProperty("--dial-right", `${l.right}px`);
}

/** Whether the start page is drawn: it is, in a Browser tab until its first navigation (or until the bar's start control). */
export function setDialShown(shown: boolean): void {
  root.hidden = !shown;
}

/** Starts the start page: loads the list and follows the Rust side's `home-layout` events for the width the panel covers. */
export async function startDial(): Promise<void> {
  await listen<HomeLayout>("home-layout", (ev) => place(ev.payload));
  // The bar's webview loads before the Rust side's setup has made the panes and the store, so the first read waits for
  // `host-ready` unless setup already finished (`host_ready`). Both listeners are registered before the question is asked,
  // and the question is asked again until setup answers, so no ordering of the two sides loses the start.
  let loaded = false;
  const once = () => {
    if (loaded) return;
    loaded = true;
    void load();
  };
  await listen("host-ready", once);
  for (let i = 0; i < 50 && !loaded; i++) {
    if (await invoke<boolean>("host_ready").catch(() => false)) once();
    else await new Promise((r) => setTimeout(r, 200));
  }
  if (!loaded) show("the application did not finish starting: the start page cannot be read");
}

async function load(): Promise<void> {
  const l = await call<HomeLayout>("home_state");
  if (l) place(l);
  const first = await call<View>("dial_list");
  if (first) {
    view = first;
    draw();
  }
}
