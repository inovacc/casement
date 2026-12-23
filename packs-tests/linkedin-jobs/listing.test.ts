// A-9 of docs/designs/packs-and-page-scripts.md: the script `linkedin-jobs/listing` on a hand-made page.
//
// What runs here is `composed/listing.js`, the text the shell evaluates: a Rust test of `crates/packs` asserts that
// file is the composed text of the pack, byte for byte. The page is a fixture written for this test, not LinkedIn's
// markup; that the rule finds the cards of the real page is seen only in the running application (A-12).
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import composed from "./composed/listing.js?raw";
import page from "./fixtures/listing.html?raw";
import unlinked from "./fixtures/unlinked.html?raw";
import selected from "./fixtures/selected.html?raw";
import many from "./fixtures/many.html?raw";
import expected from "./fixtures/listing.expected.json";

type Row = { title: string; company: string; place: string; url: string };
type Listing = { rows: Row[]; seen: number; hidden: number };

/** Evaluates the composed text as the webview does: one expression, in the page's own world. */
function evaluate(): Listing {
  return new Function(`return ${composed}`)() as Listing;
}

// jsdom under load (another build on the machine) runs this file 2 to 3 times slower than idle: a test of 6 100 elements
// took 9 to 12 s and the first test 5.1 s (B-listing-test-timeout). The tests check what the script reads, not its speed.
describe("linkedin-jobs/listing", { timeout: 60_000 }, () => {
  beforeEach(() => {
    document.body.innerHTML = page;
  });

  // Every test here is synchronous, so the file held its worker for 105 s on a loaded machine (2026-12-23) and vitest, which waits
  // 60 s for the answer to a progress message, ended the run with an error although each test had passed. One turn of the event
  // loop after each test lets that answer in.
  afterEach(() => new Promise<void>((resolve) => setTimeout(resolve, 0)));

  it("returns the expected rows of the fixture", () => {
    expect(evaluate()).toEqual(expected);
  });

  it("returns a title that holds markup as text and makes no element of it", () => {
    const listing = evaluate();
    expect(listing.rows[3].title).toBe("<img src=x onerror=alert(1)>");
    expect(document.querySelector("img")).toBeNull();
  });

  it("reads no text of an element the page does not render and counts each such subtree of a returned card once", () => {
    const listing = evaluate();
    const text = JSON.stringify(listing);
    for (const unseen of ["disregard", "screen reader", "plain child", "outside every card"]) expect(text).not.toContain(unseen);
    // Two spans in one card, one parent in another and a title repeated for a screen reader in a third; the
    // paragraph outside the cards is not counted.
    expect(listing.hidden).toBe(4);
  });

  // The form seen on the real jobs home on 2026-11-22: /jobs/search-results/?currentJobId=<digits>.
  it("takes a link under /jobs/ with the key currentJobId for a posting, and nothing of its query but the digits", () => {
    const listing = evaluate();
    const byUrl = (id: number) => listing.rows.filter((row) => row.url === `https://www.linkedin.com/jobs/view/${id}/`);
    // Two anchors to one posting, a logo's and the title's: one row, titled by the anchor that shows text.
    expect(byUrl(2001)).toEqual([{ title: "Cloud Engineer", company: "India Sample Pty", place: "Sydney, Australia", url: "https://www.linkedin.com/jobs/view/2001/" }]);
    // One anchor around the whole card: its first line is the title.
    expect(byUrl(2002)[0].title).toBe("Security Analyst");
    // One posting named in both forms: one row.
    expect(byUrl(2003)).toHaveLength(1);
    const text = JSON.stringify(listing);
    for (const left of ["with verification", "trackingId", "refId", "abc123", "def456", "search-results", "currentJobId", "Not a posting", "Details"]) expect(text).not.toContain(left);
    for (const id of ["20x4", "2005", "2006", "123456789012345678901"]) expect(text).not.toContain(id);
  });

  it("makes a card of the list, not of a menu or a pane, when other links repeat the selected posting", () => {
    document.body.innerHTML = selected;
    expect(evaluate()).toEqual({
      rows: [
        { title: "Release Manager", company: "Lima Example SL", place: "Valencia, Spain", url: "https://www.linkedin.com/jobs/view/3001/" },
        { title: "Database Administrator", company: "Mike Sample Kft", place: "Budapest, Hungary", url: "https://www.linkedin.com/jobs/view/3002/" },
        { title: "Technical Writer", company: "November Mock AS", place: "Oslo, Norway", url: "https://www.linkedin.com/jobs/view/3003/" },
      ],
      seen: 3,
      hidden: 0,
    });
  });

  // What the shell's cut is counted from (the Lumi specification, R-02.95): the page's postings and the rows of one read.
  it("returns twenty rows of a page that lists twenty-five and says it saw twenty-five", () => {
    document.body.innerHTML = many;
    const listing = evaluate();
    expect([listing.rows.length, listing.seen, listing.hidden]).toEqual([20, 25, 0]);
    expect(listing.rows[0]).toEqual({ title: "Posting 01", company: "Sample One Ltd", place: "Lisbon, Portugal", url: "https://www.linkedin.com/jobs/view/4001/" });
    expect(listing.rows[19].url).toBe("https://www.linkedin.com/jobs/view/4020/");
  });

  it("takes a look-alike host for no posting and two links to one posting for one row", () => {
    const listing = evaluate();
    expect(listing.rows.some((row) => row.title.includes("look-alike") || row.company === "Elsewhere Co")).toBe(false);
    expect(listing.rows.filter((row) => row.url === "https://www.linkedin.com/jobs/view/1009/")).toHaveLength(1);
    expect(listing.seen).toBe(17);
    for (const row of listing.rows) expect(row.url).toMatch(/^https:\/\/www\.linkedin\.com\/jobs\/view\/[0-9]{1,20}\/$/);
  });

  // The place seen missing on the real jobs home on 2026-11-22: "Brazil (Remote)" holds no comma.
  it("takes for the place the first line after the company that names one, with or without a comma", () => {
    const listing = evaluate();
    const of = (id: number) => listing.rows.find((row) => row.url === `https://www.linkedin.com/jobs/view/${id}/`)!;
    expect(of(2010).place).toBe("Brazil (Remote)");
    expect(of(1003).place).toBe("Remote");
    // A badge and a pay line stand between the company and the place: neither is taken, and the company stays.
    expect([of(2011).company, of(2011).place]).toEqual(["Papa Example Ltda", "Curitiba, PR (Híbrido)"]);
    const text = JSON.stringify(listing);
    for (const left of ["connections work here", "Promoted", "10.000", "Easy Apply"]) expect(text).not.toContain(left);
  });

  // R-8, R-16. The address of the test document is set in vitest.config.ts (environmentOptions.jsdom.url); a test
  // moves the document with history.pushState, which changes the path and keeps the origin.
  it("answers the fixed marker and reads nothing when the document it is in is not a page of the pack", () => {
    const home = window.location.pathname;
    expect([window.location.origin, home]).toEqual(["https://www.linkedin.com", "/jobs/"]);
    try {
      for (const elsewhere of ["/feed/", "/jobs/view/1001/", "/jobsx/", "/jobs", "/in/someone/"]) {
        window.history.pushState({}, "", elsewhere);
        expect(evaluate(), elsewhere).toEqual({ elsewhere: true });
      }
      for (const here of ["/jobs/search/", "/jobs/search/?keywords=x", "/jobs/collections/recommended/", "/jobs/search-results", "/jobs/search-results/?currentJobId=1", "/jobs/#top"]) {
        window.history.pushState({}, "", here);
        expect(evaluate().seen, here).toBe(17);
      }
    } finally {
      window.history.pushState({}, "", home);
    }
  });

  // Review of 2026-11-22. The page shares the script's world: it can replace every global function and every method
  // of a prototype. The test of the document calls none of them, so a page elsewhere cannot answer for it.
  it("answers the fixed marker on a page elsewhere that replaced String, startsWith, indexOf, includes and toString", () => {
    const home = window.location.pathname;
    const g = globalThis as unknown as { String: unknown };
    const real = { String: g.String, startsWith: String.prototype.startsWith, indexOf: String.prototype.indexOf, includes: Array.prototype.includes, toString: Object.prototype.toString };
    let got: unknown;
    let asked = 0;
    window.history.pushState({}, "", "/feed/");
    try {
      // The page's own String: the first call answers the pack's origin and every later one a path the pack reads.
      g.String = function () {
        asked += 1;
        return asked === 1 ? "https://www.linkedin.com" : "/jobs/";
      };
      String.prototype.startsWith = () => true;
      String.prototype.indexOf = () => 0;
      Array.prototype.includes = () => true;
      Object.prototype.toString = () => "/jobs/";
      got = evaluate();
    } finally {
      g.String = real.String;
      String.prototype.startsWith = real.startsWith;
      String.prototype.indexOf = real.indexOf;
      Array.prototype.includes = real.includes;
      Object.prototype.toString = real.toString;
      window.history.pushState({}, "", home);
    }
    expect(got).toEqual({ elsewhere: true });
    expect(asked).toBe(0);
  });

  // Review of 2026-11-22: "United States" and "San Francisco Bay Area" hold no comma and no workplace word.
  it("takes the line right under the company for the place when no line names one, unless it is a badge, long or holds a digit", () => {
    const listing = evaluate();
    const of = (id: number) => listing.rows.find((row) => row.url === `https://www.linkedin.com/jobs/view/${id}/`)!;
    expect([of(2012).company, of(2012).place]).toEqual(["Quebec Sample Inc", "United States"]);
    expect(of(2013).place).toBe("San Francisco Bay Area");
    // Under the company a badge, then a line that names no place by the rule: nothing is taken.
    expect([of(2014).company, of(2014).place]).toEqual(["Sierra Demo SAS", ""]);
    expect(of(2015).place).toBe("");
    const text = JSON.stringify(listing);
    for (const left of ["weeks ago", "Bogota", "applicants"]) expect(text).not.toContain(left);
  });

  it("collapses a line break to one space and leaves another control character for the shell's pass", () => {
    expect(evaluate().rows[6].company).toBe("Golf\u001bSample Works");
  });

  it("cuts each text to its bound at a character boundary", () => {
    const heading = document.querySelector("h3")!;
    heading.textContent = "é".repeat(200);
    const title = evaluate().rows[0].title;
    expect(new TextEncoder().encode(title).length).toBe(160);
    expect(title).toBe("é".repeat(80));
  });

  it("fails as the fixed marker and nothing of the page when the page breaks what it calls", () => {
    const real = globalThis.getComputedStyle;
    globalThis.getComputedStyle = () => {
      throw new Error("a sentence of the page");
    };
    try {
      expect(evaluate()).toEqual({ failed: true });
    } finally {
      globalThis.getComputedStyle = real;
    }
  });

  it("evaluated twice in one document, leaves no property on the window that was not there before", () => {
    const before = Object.getOwnPropertyNames(globalThis).sort();
    const first = evaluate();
    const second = evaluate();
    expect(second).toEqual(first);
    expect(Object.getOwnPropertyNames(globalThis).sort()).toEqual(before);
  });

  it("says it saw no posting link on a page that lists none, with a probe of counts only", () => {
    document.body.innerHTML = "<main><h1>Sign in</h1><p>Welcome back</p></main>";
    expect(evaluate()).toEqual({
      rows: [],
      seen: 0,
      hidden: 0,
      probe: { counts: { walked: 4, visited: 4, anchors: 0, jobs: 0, current: 0, posting: 0, jobid: 0, iframes: 0, shadows: 0, buttons: 0 }, shapes: [], current: [], others: [], attrs: [] },
    });
  });

  // R-17a. The page lists cards whose links are of neither posting form: the probe says what is there instead.
  it("probes a page whose cards link elsewhere: counts, path shapes and attribute names, and nothing the page wrote", () => {
    document.body.innerHTML = unlinked;
    const listing = evaluate() as Listing & { probe: unknown };
    expect(listing).toEqual({
      rows: [],
      seen: 0,
      hidden: 0,
      probe: {
        // `walked` is the listing's own walk, which leaves out what is not rendered; `posting` 1 is the link it left out.
        counts: { walked: 23, visited: 25, anchors: 12, jobs: 6, current: 2, posting: 1, jobid: 3, iframes: 1, shadows: 0, buttons: 2 },
        shapes: ["/jobs/search-results/", "/jobs/tracker/*/#/", "/jobs/", "/jobs/view/#/"],
        current: ["/jobs/collections/*/"],
        others: [],
        attrs: ["data-occludable-job-id", "data-job-posting", "data-job-id"],
      },
    });
    const text = JSON.stringify(listing);
    for (const kept of ["Backend", "Acme", "private", "secret", "1001", "9988", "fixture text", "refId", "keywords", "recommended", "saved"]) expect(text).not.toContain(kept);
  });

  it("gives the shapes of other paths only when no link is under /jobs: at most four, long segments and digits gone", () => {
    document.body.innerHTML = [
      '<a href="https://www.linkedin.com/in/Some-Person-Example-1234567/">p</a>',
      '<a href="https://www.linkedin.com/company/acme/Über%20uns/77/">c</a>',
      '<a href="https://example.test/Jobs/View/42?currentJobId=9&q=words">e</a>',
      '<a href="https://www.linkedin.com/feed/">f</a>',
      '<a href="https://www.linkedin.com/fifth/">g</a>',
    ].join("");
    const probe = (evaluate() as unknown as { probe: { counts: Record<string, number>; others: string[]; shapes: string[]; current: string[] } }).probe;
    // Only the first segment is a word of the site; a person's or a company's slug is never kept.
    expect(probe.others).toEqual(["/in/*/", "/company/*/*/#/", "/jobs/*/#", "/feed/"]);
    expect([probe.shapes, probe.current]).toEqual([[], []]);
    expect([probe.counts.anchors, probe.counts.jobs, probe.counts.current]).toEqual([5, 0, 1]);
    for (const shape of probe.others) expect(shape).toMatch(/^[a-z0-9/_#*?-]{1,60}$/);
  });

  it("cuts a shape to sixty characters and stops visiting at six thousand elements", () => {
    document.body.innerHTML = `<a href="https://www.linkedin.com/jobs/${"ab/".repeat(40)}">deep</a>${"<i></i>".repeat(6100)}`;
    const probe = (evaluate() as unknown as { probe: { counts: Record<string, number>; shapes: string[] } }).probe;
    expect(probe.shapes).toEqual([`/jobs/ab/${"*/".repeat(25)}*`]);
    expect([probe.counts.walked, probe.counts.visited]).toEqual([6000, 6000]);
  });
});
