// The commercial sites `/app <name> [words]` knows (operator, 2026-12-02: "slash comandos para YouTube, Google, Gmail, LinkedIn y
// todos los productos comerciales parecidos", then "vamos a ponerlos todos en /app [app name], con auto completado").
// `/app <name>` opens the site in its Casement app (the Browser app when it has none); `/app <name> <words>` opens that
// site's own search for the words. One navigation, nothing typed or pressed in the page.
//
// Each search address was opened in the live page through `casement --lumi` on 2026-12-02 and `/tab url` read back the same
// address (YouTube, Google, Instagram, Facebook, Medium); Gmail and X, not signed in on the development profile, went to
// their sign-in with the search kept in the return address. LinkedIn's was read back the same way after this file was written.

/** A site: its command, the Casement app its tab belongs to, and its addresses. */
export type Site = {
  name: string;
  aliases: string[];
  label: string;
  /** The app's id in Casement's list; `browser` for a site with no app of its own. */
  app: string;
  home: string;
  /** The site's search address for the words. */
  search: (words: string) => string;
};

const q = (words: string) => encodeURIComponent(words.trim().replace(/\s+/g, " "));
/** The words as a board's slug: lower case, no accents, joined by a dash (the `slug` parameter type of the jobs domain). */
export const slug = (words: string) => words.normalize("NFD").replace(/[̀-ͯ]/g, "").toLocaleLowerCase().replace(/[^a-z0-9]+/g, "-").replace(/^-+|-+$/g, "");

export const SITES: Site[] = [
  { name: "youtube", aliases: ["yt"], label: "YouTube", app: "youtube", home: "https://www.youtube.com/", search: (w) => `https://www.youtube.com/results?search_query=${q(w)}` },
  { name: "google", aliases: ["search", "buscar"], label: "Google", app: "google", home: "https://www.google.com/", search: (w) => `https://www.google.com/search?q=${q(w)}` },
  { name: "gmail", aliases: [], label: "Gmail", app: "gmail", home: "https://mail.google.com/", search: (w) => `https://mail.google.com/mail/u/0/#search/${q(w)}` },
  { name: "x", aliases: ["twitter"], label: "X", app: "x", home: "https://x.com/", search: (w) => `https://x.com/search?q=${q(w)}` },
  { name: "facebook", aliases: ["fb"], label: "Facebook", app: "facebook", home: "https://www.facebook.com/", search: (w) => `https://www.facebook.com/search/top?q=${q(w)}` },
  { name: "medium", aliases: [], label: "Medium", app: "medium", home: "https://medium.com/", search: (w) => `https://medium.com/search?q=${q(w)}` },
  { name: "linkedin", aliases: [], label: "LinkedIn", app: "linkedin", home: "https://www.linkedin.com/", search: (w) => `https://www.linkedin.com/search/results/all/?keywords=${q(w)}` },
  // The job boards with a search of their own: the addresses are the `search` routes of the job-board packs (`sites/<id>/pack.json`).
  { name: "indeed", aliases: [], label: "Indeed", app: "indeed", home: "https://br.indeed.com/", search: (w) => `https://br.indeed.com/jobs?q=${q(w)}` },
  { name: "gupy", aliases: [], label: "Gupy", app: "gupy", home: "https://portal.gupy.io/", search: (w) => `https://portal.gupy.io/job-search/term=${q(w)}` },
  { name: "vagas", aliases: ["vagas.com"], label: "Vagas.com", app: "vagas", home: "https://www.vagas.com.br/", search: (w) => `https://www.vagas.com.br/vagas-de-${slug(w)}` },
  // Catho and InfoJobs: read in the live page on 2026-12-03 with `/sources try` (19 and 20 postings for "desenvolvedor").
  { name: "catho", aliases: [], label: "Catho", app: "catho", home: "https://www.catho.com.br/", search: (w) => `https://www.catho.com.br/vagas/${slug(w)}/` },
  { name: "infojobs", aliases: [], label: "InfoJobs", app: "infojobs", home: "https://www.infojobs.com.br/", search: (w) => `https://www.infojobs.com.br/empregos.aspx?palabra=${q(w)}` },
  { name: "bumeran", aliases: [], label: "Bumeran", app: "bumeran", home: "https://www.bumeran.com.ar/", search: (w) => `https://www.bumeran.com.ar/empleos-busqueda-${slug(w)}.html` },
  { name: "remoteok", aliases: [], label: "RemoteOK", app: "remoteok", home: "https://remoteok.com/", search: (w) => `https://remoteok.com/?search=${q(w)}` },
  { name: "weworkremotely", aliases: ["wwr"], label: "We Work Remotely", app: "weworkremotely", home: "https://weworkremotely.com/", search: (w) => `https://weworkremotely.com/remote-jobs/search?term=${q(w)}` },
  { name: "instagram", aliases: [], label: "Instagram", app: "instagram", home: "https://www.instagram.com/", search: (w) => `https://www.instagram.com/explore/search/keyword/?q=${q(w)}` },
];

/** The address a site opens: its search with words, its home without. */
export function siteAddress(site: Site, words: string): string {
  return words.trim() ? site.search(words) : site.home;
}

/** One of Casement's apps, as `app_list` gives it. */
export type AppRow = { id: string; name: string };

const key = (value: string) => value.trim().replace(/\s+/g, " ").normalize("NFKC").toLocaleLowerCase();

/** What `/app <name> [words]` opens: the app, what to call it, and the address when one is asked. */
export type Target = { app: string; label: string; address?: string; words: string };

type Candidate = { k: string; site?: Site; app?: AppRow };

/** The longest app name, app id, site name or site alias the text starts with (whole words), or none. */
function leadingName(input: string, apps: AppRow[]): Candidate | undefined {
  const text = key(input);
  const candidates: Candidate[] = [
    ...SITES.flatMap((site) => [site.name, site.label, ...site.aliases].map((n) => ({ k: key(n), site }))),
    ...apps.flatMap((app) => [app.id, app.name].map((n) => ({ k: key(n), app }))),
  ];
  const fits = candidates.filter((c) => text === c.k || text.startsWith(`${c.k} `)).sort((a, b) => b.k.length - a.k.length);
  return fits[0];
}

/** The name `pickTarget` would take from the start of `input` and what follows it, as typed with single spaces; none when no name fits. */
export function splitName(input: string, apps: AppRow[]): { name: string; rest: string } | null {
  const hit = leadingName(input, apps);
  if (!hit) return null;
  const raw = input.trim().replace(/\s+/g, " ");
  return { name: raw.slice(0, hit.k.length), rest: raw.slice(hit.k.length).trim() };
}

/**
 * Reads `<name> [words]`: the longest app name, app id, site name or site alias the text starts with, then the words.
 * A site opens its search for the words; an app with no known search takes an address after its name and refuses other words.
 */
export function pickTarget(input: string, apps: AppRow[]): Target | string {
  const raw = input.trim().replace(/\s+/g, " ");
  const hit = leadingName(input, apps);
  if (!hit) return `I couldn't find “${raw}” among Casement's apps and sites. /app lists them.`;
  const words = raw.slice(hit.k.length).trim();
  const site = hit.site ?? SITES.find((s) => s.app !== "browser" && s.app === hit.app?.id);
  // an address after a site with a search opens there, not searched as words (2026-12-03: `/app catho https://www.catho.com.br/vagas/desenvolvedor/`
  // opened /vagas/https-www-catho-com-br-vagas-desenvolvedor/); only an explicit scheme, so "node.js" stays a search
  if (site && /^https?:\/\/\S+$/i.test(words)) return { app: site.app, label: site.label, address: words, words: "" };
  if (site) return { app: site.app, label: site.label, address: words || site.app === "browser" ? siteAddress(site, words) : undefined, words };
  const app = hit.app as AppRow;
  if (!words) return { app: app.id, label: app.name, words };
  if (/^(https?:\/\/|about:)|^[^\s/]+\.[^\s/]+/.test(words) && !/\s/.test(words)) return { app: app.id, label: app.name, address: words, words: "" };
  return `${app.name} has no search Casement knows. Use /app ${app.name} <address>.`;
}

/** The names `/app` completes: every app, then the sites that have no app of their own. */
export function appNames(apps: AppRow[]): string[] {
  const names = apps.map((a) => a.name);
  const taken = new Set(names.map(key));
  return [...names, ...SITES.filter((s) => s.app === "browser" && !taken.has(key(s.label))).map((s) => s.label)];
}

/** The names that start with what was typed after `/app `, for the list under the box. */
export function completeApp(typed: string, apps: AppRow[]): string[] {
  const t = key(typed);
  return appNames(apps).filter((n) => key(n).startsWith(t));
}
