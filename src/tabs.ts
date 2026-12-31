// The tab strip: draws the tabs the Rust side keeps (`src-tauri/src/tabs.rs`) and asks it to add, select or close one. Every title is
// set as text, never as markup. The strip is the window's only chrome; what is drawn under it depends on the active tab's kind
// (`bar.ts` decides, from the payload this file hands it).
import "./tabs.css";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { followIcons, tabIcon } from "./icons";
import { badgeLabel, badgeSpeech } from "./unread";
import { inWords } from "./errors";

export type TabKind = "home" | "browser" | "site";
/** `start` is true for a Browser tab whose start page (search box and site grid) is shown. */
export type TabInfo = {
  id: number;
  app: string | null;
  /** The added account the tab is in (`src-tauri/src/accounts.rs`); null in the app's default account. The title already carries its name. */
  account: string | null;
  account_name: string | null;
  kind: TabKind;
  title: string;
  url: string;
  home: boolean;
  start: boolean;
  /** The tab's account is locked behind the PIN (`src-tauri/src/lock.rs`): `url` is blank and `title` is only the app and the account; the lock panel is drawn (`lock-screen.ts`). */
  locked: boolean;
  /** How many unread the page's title says (`src-tauri/src/unread.rs`); 0 when there is none, the app reads no count, or the tab is locked. */
  unread: number;
  /** Nobody uses it: its page sleeps or was closed, and comes back when the tab is pressed (`src-tauri/src/rest.rs`). */
  resting: boolean;
};
export type TabsView = { tabs: TabInfo[]; active: number };
type HomeLayout = { shown: boolean; right: number };

const list = document.getElementById("tabs-list") as HTMLElement;
const fresh = document.getElementById("tab-new") as HTMLButtonElement;

function el<K extends keyof HTMLElementTagNameMap>(tag: K, className?: string, text?: string): HTMLElementTagNameMap[K] {
  const node = document.createElement(tag);
  if (className) node.className = className;
  if (text !== undefined) node.textContent = text;
  return node;
}

/** Resolves once the Rust side's setup has made the tabs: its commands cannot be answered before. */
async function hostReady(): Promise<void> {
  await new Promise<void>((resolve) => {
    let done = false;
    const finish = () => {
      if (!done) {
        done = true;
        resolve();
      }
    };
    void listen("host-ready", finish);
    void (async () => {
      for (let i = 0; i < 50 && !done; i++) {
        if (await invoke<boolean>("host_ready").catch(() => false)) return finish();
        await new Promise((r) => setTimeout(r, 200));
      }
    })();
  });
}

/**
 * Starts the strip. `onChange` hears every state of the tabs (the first read included); `onError` hears a command's refusal.
 * The width the panel covers (`home-layout`) is kept in `--area-right`, which places Home, the bar and the start page.
 */
export async function startTabs(onChange: (view: TabsView) => void, onError: (message: string) => void): Promise<void> {
  const act = async (command: string, args?: Record<string, unknown>): Promise<void> => {
    try {
      await invoke(command, args);
    } catch (e) {
      onError(inWords(e));
    }
  };

  let shown: TabsView | null = null;
  const draw = (view: TabsView): void => {
    shown = view;
    list.replaceChildren(
      ...view.tabs.map((tab) => {
        const on = tab.id === view.active;
        const wrap = el("div", "tabs__tab" + (on ? " tabs__tab--active" : tab.resting ? " tabs__tab--resting" : ""));
        const select = el("button", "tabs__select", tab.title);
        select.type = "button";
        select.setAttribute("role", "tab");
        select.setAttribute("aria-selected", String(on));
        select.title = tab.url || tab.title;
        select.addEventListener("click", () => void act("tab_select", { id: tab.id }));
        const close = el("button", "tabs__close", "×");
        close.type = "button";
        close.setAttribute("aria-label", `Close tab ${tab.title}`);
        close.addEventListener("click", () => void act("tab_close", { id: tab.id }));
        // Where a browser draws the site's icon: the application's or the page's icon (`icons.ts`), the title's first letter
        // while there is none. Decoration only.
        const mark = el("span", "tabs__mark");
        const icon = tabIcon(tab.app, tab.url);
        if (icon) {
          mark.classList.add("tabs__mark--icon");
          const image = el("img");
          image.src = icon;
          image.alt = "";
          mark.append(image);
        } else {
          mark.textContent = (tab.title.trim()[0] ?? "").toUpperCase();
        }
        mark.setAttribute("aria-hidden", "true");
        // The tab's unread count, as a badge before the close button (`unread.ts`); none for 0, and a locked tab's is 0.
        const label = badgeLabel(tab.unread);
        if (label) {
          const badge = el("span", "tabs__badge", label);
          badge.setAttribute("aria-label", badgeSpeech(tab.unread));
          wrap.append(mark, select, badge, close);
        } else {
          wrap.append(mark, select, close);
        }
        return wrap;
      }),
    );
    onChange(view);
  };

  // An icon a page gave redraws the strip with it.
  void followIcons(() => { if (shown) draw(shown); });
  fresh.addEventListener("click", () => void act("tab_new"));
  const place = (l: HomeLayout): void => document.documentElement.style.setProperty("--area-right", `${l.right}px`);
  await listen<TabsView>("tabs-changed", (ev) => draw(ev.payload));
  await listen<HomeLayout>("home-layout", (ev) => place(ev.payload));
  await hostReady();
  try {
    place(await invoke<HomeLayout>("home_state"));
    draw(await invoke<TabsView>("tabs_list"));
  } catch (e) {
    onError(inWords(e));
  }
}
