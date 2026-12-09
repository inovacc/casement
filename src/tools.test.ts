// A-16 (docs/designs/packs-and-page-scripts.md): what `/tools call` returns holds a page's text character for character and adds no
// markup of its own. How the panel draws that text is the library's and is seen in the running application (A-16b).
import { beforeEach, describe, expect, it, vi } from "vitest";

const invoke = vi.fn();
vi.mock("@tauri-apps/api/core", () => ({ invoke: (...args: unknown[]) => invoke(...args) }));

import { cutLine, line, shown, toolsCommand } from "./tools";
import { packLine, packsCommand } from "./packs";
import { probeLines, removedLines, scriptText } from "./history";

const MARKUP = "<img src=x onerror=alert(1)>";
const posting = { title: MARKUP, company: "Acme & <b>Sons</b>", place: "Lisbon", url: "https://www.linkedin.com/jobs/view/1/" };
const called = { tool: "job_search_listed_postings", domain: "jobs", found: 3, read: 1, items: "postings", result: { postings: [posting], total: 3, dropped: 0 } };

// With braces: a function returned from `beforeEach` is run as its cleanup, and `mockReset` returns the mock.
beforeEach(() => {
  invoke.mockReset();
});

describe("/tools call", () => {
  it("returns a title that holds markup character for character", async () => {
    invoke.mockResolvedValue(called);
    const text = await toolsCommand("call job_search_listed_postings");
    expect(invoke).toHaveBeenCalledWith("tools_call", { name: "job_search_listed_postings", args: null });
    expect(text).toContain(MARKUP);
    expect(text).toContain("Acme & <b>Sons</b>");
    expect(text).not.toContain("&lt;");
    expect(text.split("\n")).toEqual([
      "job_search_listed_postings answered through the jobs runtime: found 3, read 1. /history shows the step; /runtimes shows the runtime.",
      `1) ${MARKUP}  ·  Acme & <b>Sons</b>  ·  Lisbon`,
      "   https://www.linkedin.com/jobs/view/1/",
    ]);
  });

  it("adds no markup of its own to a line", () => {
    const plain = line({ title: "Staff Engineer", company: "Acme", place: "Lisbon", url: "https://www.linkedin.com/jobs/view/1/" }, 1);
    expect(plain).toBe("1) Staff Engineer  ·  Acme  ·  Lisbon\n   https://www.linkedin.com/jobs/view/1/");
    expect(plain).not.toMatch(/[<>]/);
    expect(shown(called)).toEqual([`1) ${MARKUP}  ·  Acme & <b>Sons</b>  ·  Lisbon\n   https://www.linkedin.com/jobs/view/1/`]);
  });

  // The Lumi specification, R-02.95 and R-02.98: a listing the page held more of says so on one fixed line, and offers no next page.
  it("says a listing was cut, by how many, and offers no token it does not have", async () => {
    const cut = { ...called, found: 25, result: { postings: [posting], total: 25, dropped: 0, total_items: 25, returned_items: 20, truncated: true, omitted: 5 } };
    invoke.mockResolvedValue(cut);
    const lines = (await toolsCommand("call job_search_listed_postings")).split("\n");
    expect(lines[lines.length - 1]).toBe("This result was cut: 20 of 25 returned, 5 left out. There is no next page to ask for.");
    expect(lines.join("\n")).not.toContain("continuation_token");
    expect(cutLine({ truncated: true, continuation_token: "t" })).toBe("More follow this page: the result carries a continuation_token for the next one.");
    expect(cutLine({ total_items: 3, returned_items: 3 })).toBeNull();
    expect(shown(called)).toHaveLength(1);
  });

  // R-02.94: the shell's fixed words for a removal are printed as they came, after the items.
  it("prints what the read removed in the shell's words", async () => {
    const notice = "Reading the postings listed in Job Search: hidden text was left out (2). What was read is not the whole text.";
    invoke.mockResolvedValue({ ...called, notices: [notice] });
    const lines = (await toolsCommand("call job_search_listed_postings")).split("\n");
    expect(lines[lines.length - 1]).toBe(notice);
    invoke.mockResolvedValue(called);
    expect(await toolsCommand("call job_search_listed_postings")).not.toContain("left out");
  });

  it("says a refusal as the shell worded it", async () => {
    invoke.mockImplementation(async () => {
      throw "`job_search_listed_postings` was not answered (not_found): no page this pack reads is open.";
    });
    expect(await toolsCommand("call job_search_listed_postings")).toBe("`job_search_listed_postings` was not answered (not_found): no page this pack reads is open.");
  });
});

describe("/history", () => {
  it("says which script ran and its counts", () => {
    expect(scriptText({ pack: "linkedin-jobs", version: "0.1.0", hash: "3f9a61c0b2d4", name: "listing", seen: 3, rows: 1, dropped: 0, hidden: 2, bytes: 214 })).toBe(
      "script linkedin-jobs 0.1.0 listing 3f9a61c0b2d4: seen 3, rows 1, dropped 0, hidden 2, 214 B",
    );
    expect(scriptText({ pack: "linkedin-jobs", version: "0.1.0", hash: "3f9a61c0b2d4", name: "listing" })).toBe("script linkedin-jobs 0.1.0 listing 3f9a61c0b2d4");
  });

  // R-02.94: beside the step, the tool's label, the kind and the count; a kind with no count says nothing.
  it("says what a step's read removed, by label, kind and count", () => {
    const label = "Reading the postings listed in Job Search";
    expect(removedLines(label, { hidden_text: 2, invisible_characters: 3 })).toEqual([
      `      ${label}: hidden text was left out (2). What was read is not the whole text.`,
      `      ${label}: invisible characters were removed (3).`,
    ]);
    expect(removedLines(label, { hidden_text: 0, invisible_characters: 1 })).toEqual([`      ${label}: invisible characters were removed (1).`]);
    expect(removedLines(label, {})).toEqual([]);
  });

  it("prints the probe of a read that saw nothing on lines of its own, and no empty list", () => {
    const counts = { walked: 40, visited: 900, anchors: 30, jobs: 5, current: 4, posting: 0, jobid: 7, iframes: 1, shadows: 0, buttons: 12 };
    expect(probeLines({ counts, shapes: ["/jobs/", "/jobs/tracker/"], current: ["/jobs/collections/recommended/"], others: [], attrs: ["data-job-id"] })).toEqual([
      "      probe: walked 40, visited 900, anchors 30, under /jobs 5, with currentJobId 4, posting links, rendered or not 0, elements with a job-id attribute 7, iframes 1, shadow roots 0, buttons 12",
      "      probe paths under /jobs: /jobs/  /jobs/tracker/",
      "      probe paths under /jobs with currentJobId: /jobs/collections/recommended/",
      "      probe attribute names with job: data-job-id",
    ]);
  });
});

describe("/packs", () => {
  it("prints a loaded pack with each script and its hash, and a refused one with its place", async () => {
    invoke.mockResolvedValue({
      packs: [
        { id: "linkedin-jobs", version: "0.1.0", state: "loaded", scripts: [{ name: "listing", hash: "3f9a61c0b2d4" }] },
        { id: "other", state: "refused", file: "extract/x.js", reason: "fetch", line: 4 },
      ],
    });
    expect(await packsCommand()).toBe("linkedin-jobs 0.1.0 listing 3f9a61c0b2d4 loaded\nother refused: extract/x.js, line 4: fetch");
    expect(invoke).toHaveBeenCalledWith("packs_list");
    expect(packLine({ id: "other", state: "refused", file: "pack.json", reason: "the manifest is not valid", line: null })).toBe("other refused: pack.json: the manifest is not valid");
  });
});
