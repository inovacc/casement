// The host command of Job Search's saved postings: `/postings` and `/postings more`. The Rust side (`src-tauri/src/postings.rs`)
// records the read in the audit history, asks the `jobs` domain's runtime, which asks the shell's broker, and hands back one page.
// It runs no turn.
import { invoke } from "@tauri-apps/api/core";
import { inWords } from "./errors";

type Cursor = { saved_at: number; row: number };
type Posting = { title: string | null; company: string | null; place: string | null; saved_at: number; link: string | null };
type Page = { postings: Posting[]; next?: Cursor; total: number };
/** `history` is a sentence when the read's record could not be finished; the page is shown all the same. */
type Listing = { page: Page; history: string | null };

const USAGE = "Usage: /postings [more]";
const PAGE = 20;
const MS_PER_SECOND = 1000;

/** Where the last page ended, and how many postings were shown up to it; `null` when the list was shown to its end or not at all. */
let held: { next: Cursor; shown: number } | null = null;

/** A stored time (Unix seconds) as the local date, `YYYY-MM-DD`. */
function day(seconds: number): string {
  const d = new Date(seconds * MS_PER_SECOND);
  const two = (n: number) => String(n).padStart(2, "0");
  return `${d.getFullYear()}-${two(d.getMonth() + 1)}-${two(d.getDate())}`;
}

function line(posting: Posting, n: number): string {
  const head = [posting.title ?? "(no title)", posting.company ?? "(no company)", posting.place ?? "(no place)", `saved ${day(posting.saved_at)}`];
  return `${n}) ${head.join("  ·  ")}\n   ${posting.link ?? "(no link)"}`;
}

/**
 * `/postings`: the first page of the saved postings, newest first: title, company, place, the day it was saved and its link, with the
 * count of all of them. `/postings more`: the page after the last one shown.
 */
export async function postingsCommand(args: string): Promise<string> {
  const word = args.trim();
  if (word !== "" && word !== "more") return USAGE;
  if (word === "more" && held === null) return "There is no further page. /postings shows the list from its start.";
  const from = word === "more" && held !== null ? held : null;
  try {
    const listing = await invoke<Listing>("postings_list", { limit: PAGE, after: from === null ? null : from.next });
    const { page } = listing;
    const note = typeof listing.history === "string" ? [listing.history] : [];
    if (page.total === 0) {
      held = null;
      return ["No saved postings yet.", ...note].join("\n");
    }
    const first = (from === null ? 0 : from.shown) + 1;
    const shown = first - 1 + page.postings.length;
    held = page.next === undefined ? null : { next: page.next, shown };
    const lines = [`Saved postings: ${page.total}. Showing ${first} to ${shown}, newest first.`, ...page.postings.map((p, i) => line(p, first + i))];
    lines.push(held === null ? "That is the end of the list." : "/postings more shows the next page.");
    return [...lines, ...note].join("\n");
  } catch (error) {
    return typeof error === "string" ? inWords(error) : `The saved postings could not be read: ${inWords(error)}`;
  }
}
