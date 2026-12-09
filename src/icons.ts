// The icon of an application or a page, for its Home tile and its tab (operator, 2026-12-04: "no se muestran los iconos de los
// apps ni en las pestañas"). First a mark shipped with Casement; otherwise the icon the page gave when it last loaded, kept by
// `src-tauri/src/icons.rs` as a data address under the application's id, or `host-<host>` for a page in the Browser. Home draws
// it with no contact to the site.
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

// Brand marks are local copies of the publishers' own assets: X's SVG from its Brand Toolkit, and the Medium and Facebook
// favicons served by those sites. Keeping them local means Home does not contact a platform just to draw its tile.
export const officialMarks: Record<string, string> = {
  x: new URL("./assets/brands/x.svg", import.meta.url).href,
  instagram: new URL("./assets/brands/instagram.ico", import.meta.url).href,
  linkedin: new URL("./assets/brands/linkedin.ico", import.meta.url).href,
  medium: new URL("./assets/brands/medium.ico", import.meta.url).href,
  facebook: new URL("./assets/brands/facebook.ico", import.meta.url).href,
  picpay: new URL("./assets/brands/picpay.png", import.meta.url).href,
  govbr: new URL("./assets/brands/govbr.png", import.meta.url).href,
  agilize: new URL("./assets/brands/agilize.png", import.meta.url).href,
  "reclame-aqui": new URL("./assets/brands/reclame-aqui.ico", import.meta.url).href,
  msn: new URL("./assets/brands/msn.ico", import.meta.url).href,
  chatgpt: new URL("./assets/brands/chatgpt.png", import.meta.url).href,
  "cloudflare-dashboard": new URL("./assets/brands/cloudflare.ico", import.meta.url).href,
};
export const builtInMarks: Record<string, string> = {
  browser: new URL("./assets/brands/casement-browser.svg", import.meta.url).href,
  jobs: new URL("./assets/brands/casement-jobs.svg", import.meta.url).href,
};

// The other applications' marks (operator, 2026-12-04: "ajusta el resto de iconos"): each brand's public icon, 64 px, taken
// once through Google's favicon service (`https://www.google.com/s2/favicons?domain=<domain>&sz=64`) and shipped here, since
// a plain request to the sites themselves was refused by half of them (Itaú, Santander and Catho 403, Nubank 404, BB 503).
// One file per brand; an application's `-pj` or `-open` variant takes its bank's.
const brands = [
  "indeed", "glassdoor", "catho", "gupy", "infojobs", "vagas", "bumeran", "remoteok", "weworkremotely", "greenhouse", "lever",
  "github", "youtube", "google", "bb", "itau", "santander", "bradesco", "caixa", "nubank", "inter", "btg", "c6", "safra",
  "sicoob", "sicredi", "banrisul", "mercado-pago", "pagbank", "original", "google-chat", "jira",
] as const;
const brandMarks: Record<string, string> = {
  ...Object.fromEntries(brands.map((b) => [b, new URL(`./assets/brands/${b}.png`, import.meta.url).href])),
  // The service gives Gmail and Calendar the generic Google "G"; theirs are the icons their own pages gave in Casement
  // (`icons.rs`, 2026-12-04), kept as files.
  gmail: new URL("./assets/brands/gmail.ico", import.meta.url).href,
  "google-calendar": new URL("./assets/brands/google-calendar.ico", import.meta.url).href,
};

/** The brand of an application id: `bb-pj` and `bb-open` are `bb`'s, `github-vagas` is `github`'s. */
function brandOf(id: string): string {
  if (id === "github-vagas") return "github";
  return id.replace(/-(pj|open)$/, "");
}

let learned: Record<string, string> = {};
const watchers: Array<() => void> = [];
let started: Promise<void> | null = null;

async function reload(): Promise<void> {
  try {
    learned = await invoke<Record<string, string>>("app_icons");
  } catch {
    learned = {};
  }
  for (const w of watchers) w();
}

/** Reads the kept icons once and follows them; `onChange` runs after every change. */
export function followIcons(onChange: () => void): Promise<void> {
  watchers.push(onChange);
  started ??= (async () => {
    await listen<string>("icons-changed", () => void reload());
    await reload();
  })();
  return started;
}

/** The icon of an application's Home tile: a shipped mark first, then the one its page gave. */
export function appIcon(id: string): { src: string; shipped: boolean } | null {
  const shipped = officialMarks[id] ?? builtInMarks[id] ?? brandMarks[brandOf(id)];
  if (shipped) return { src: shipped, shipped: true };
  return learned[id] ? { src: learned[id], shipped: false } : null;
}

/** The icon of a tab: its page's host in the Browser, otherwise its application's. */
export function tabIcon(app: string | null, url: string): string | null {
  if (!app || app === "browser") {
    let host = "";
    try {
      host = new URL(url).host.replace(/^www\./, "").toLowerCase();
    } catch {
      host = "";
    }
    return (host && learned[`host-${host}`]) || (app ? appIcon(app)?.src ?? null : null);
  }
  return appIcon(app)?.src ?? null;
}
