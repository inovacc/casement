// The document-start script of the page webview (PROPOSED, spec/26 section 27.4, H-168): installs the library's permission watchers
// before the page's first script and reports each refused request to the host. Compiled by `pnpm build:watchers`
// (`vite.watchers.config.ts`) into `src-tauri/watchers-dist/watchers.js`, which the Rust side injects (`src-tauri/src/watchers.rs`).
//
// The page webview has no IPC, so a report is a small POST to the app's custom scheme `lumi-watch`: `{kind, origin, at}`, never content.
// What the page can see of this: the beacon call goes through functions captured here, before the page's scripts, so a later
// replacement of `navigator.sendBeacon` or `fetch` by the page does not stop a report.
import { installWatchers, WATCHER_KINDS, type PermissionReport } from "../shared/specs/lumi/core/web/page/src/watchers";

const base = /Windows/i.test(navigator.userAgent) ? "http://lumi-watch.localhost" : "lumi-watch://localhost";
const url = `${base}/report`;
const beacon = typeof navigator.sendBeacon === "function" ? navigator.sendBeacon.bind(navigator) : null;
const post = typeof fetch === "function" ? fetch.bind(globalThis) : null;

function send(report: PermissionReport): void {
  const body = JSON.stringify(report);
  try {
    if (beacon?.(url, body)) return;
  } catch {
    /* fall through to fetch */
  }
  try {
    void post?.(url, { method: "POST", mode: "no-cors", keepalive: true, body }).catch(() => undefined);
  } catch {
    /* the report is lost; the refusal is not */
  }
}

// The microphone, the camera and notifications are answered by the host's native permission handler
// (`src-tauri/src/watchers.rs`, `decide`), which allows them only on the own page of an application whose permissions list
// them. Refusing them in this early page-world hook would keep an allowed request from ever reaching that handler. Observed
// 2026-12-09 in Gmail and WhatsApp: with the notifications hook installed, `Notification.permission` read "denied" and
// `Notification.requestPermission()` answered "denied" while `navigator.permissions.query` read "granted".
// A new window is answered by the host too (`src-tauri/src/tabs.rs`, `on_new_window`), which knows the tab's application and
// its sign-in hosts: a sign-in popup becomes a real window, any other popup is refused there, a link to a new tab is routed.
// Observed 2026-12-10 in Reddit: with the window hook installed, a real click on Google's sign-in button (its frame built
// with `ux_mode=popup`) reached nothing, because `window.open` answered `null` inside the page; started with
// `task run:without WITHOUT=watchers` the same click opened Google's sign-in window (`docs/BUGS.md`,
// B-google-sign-in-popup-is-moved-into-the-tab).
const HOST_ANSWERS: readonly string[] = ["microphone", "camera", "notifications", "window"];
installWatchers(send, { kinds: WATCHER_KINDS.filter((kind) => !HOST_ANSWERS.includes(kind)) });
