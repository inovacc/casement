// What the right click of a page puts in Lumi's question box.
import { beforeEach, describe, expect, it } from "vitest";
import { putQuote, withQuote } from "./quote";

const QUOTE = { text: "one\ntwo", title: "A page", url: "https://site.test/a" };

describe("a quote in the question box", () => {
  it("goes with its source, and leaves the caret where the question is written", () => {
    expect(withQuote("", QUOTE, 4000)).toBe("> one\n> two\n(A page, https://site.test/a)\n\n");
  });

  it("goes after what the person had written", () => {
    expect(withQuote("What is this? \n", QUOTE, 4000)).toBe("What is this?\n\n> one\n> two\n(A page, https://site.test/a)\n\n");
  });

  it("is only the source when nothing was marked", () => {
    expect(withQuote("", { ...QUOTE, text: "" }, 4000)).toBe("(A page, https://site.test/a)\n\n");
  });

  it("fits exactly, and one character more is cut and says so", () => {
    const long = { ...QUOTE, text: "x".repeat(500) };
    const whole = withQuote("", long, 4000)!;
    expect(withQuote("", long, whole.length)).toBe(whole);
    const cut = withQuote("", long, whole.length - 1)!;
    expect(cut.length).toBeLessThanOrEqual(whole.length - 1);
    expect(cut).toContain("\n> […]\n(A page, https://site.test/a)");
  });

  it("is not put when what is written leaves no room", () => {
    expect(withQuote("x".repeat(3950), { ...QUOTE, text: "y".repeat(200) }, 4000)).toBeNull();
    expect(withQuote("x".repeat(3990), { ...QUOTE, text: "" }, 4000)).toBeNull();
  });

  it("never cuts a character in two", () => {
    for (let max = 200; max < 204; max += 1) {
      expect(withQuote("", { ...QUOTE, text: "😀".repeat(300) }, max)).not.toMatch(/[\uD800-\uDBFF](?![\uDC00-\uDFFF])/);
    }
  });
});

describe("the panel", () => {
  beforeEach(() => {
    document.body.innerHTML = "";
  });

  it("is opened when it is folded, takes the quote as typed text and has the keyboard", async () => {
    const heard: string[] = [];
    const tab = document.createElement("button");
    tab.className = "lumi-edge-tab";
    tab.addEventListener("click", () => {
      document.body.innerHTML = '<textarea class="lumi-textarea" maxlength="4000"></textarea>';
      document.querySelector("textarea")!.addEventListener("input", (e) => heard.push((e.target as HTMLTextAreaElement).value));
    });
    document.body.append(tab);
    expect(await putQuote(QUOTE)).toBeNull();
    expect(heard).toEqual(["> one\n> two\n(A page, https://site.test/a)\n\n"]);
    expect(document.activeElement).toBe(document.querySelector("textarea"));
  });

  it("says when there is no box to put it in", async () => {
    expect(await putQuote(QUOTE)).toBe("no-box");
  });
});
