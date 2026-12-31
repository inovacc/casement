// What the person marked in a page and sent to Lumi with the right click (`src-tauri/src/page_menu.rs`, BACKLOG B-158). It goes to the
// question box as a quote with its source, after what is written there; the person adds the question and sends. Nothing is sent here.
//
// The library's panel has no way yet for its host to put something in the box (asked of inovacc-shared/specs, 2026-12-30), so the box
// is found by its class and written as a person's typing is: this module goes when the library has one.

export type Quote = { text: string; title: string; url: string };

/** The least of the marked text worth putting in the box: with less room than this it is not put, and the person is told. */
const LEAST = 80;
const CUT = "\n> […]";

/** The box's text with `quote` after `draft`, cut to `max` characters; null when what is written leaves no room for it. */
export function withQuote(draft: string, quote: Quote, max: number): string | null {
  const before = draft.trim() === "" ? "" : `${draft.trimEnd()}\n\n`;
  const source = [quote.title, quote.url].filter(Boolean).join(", ");
  const said = quote.text === "" ? "" : `> ${quote.text.replace(/\n/g, "\n> ")}`;
  const after = `${said === "" ? "" : "\n"}(${source})\n\n`;
  const room = max - before.length - after.length;
  if (said.length <= room) return before + said + after;
  if (said === "" || room - CUT.length < LEAST) return null;
  // Not in the middle of a character of two units.
  const kept = said.slice(0, room - CUT.length).replace(/[\uD800-\uDBFF]$/, "");
  return before + kept + CUT + after;
}

/** The panel's question box; opens the panel first when it is folded. */
async function questionBox(): Promise<HTMLTextAreaElement | null> {
  document.querySelector<HTMLButtonElement>(".lumi-edge-tab")?.click();
  for (let tries = 0; tries < 40; tries += 1) {
    const box = document.querySelector<HTMLTextAreaElement>("textarea.lumi-textarea");
    if (box) return box;
    await new Promise((resolve) => setTimeout(resolve, 50));
  }
  return null;
}

/** Puts `quote` in the question box; answers why not when it could not. */
export async function putQuote(quote: Quote): Promise<"no-box" | "no-room" | null> {
  const box = await questionBox();
  if (!box) return "no-box";
  const text = withQuote(box.value, quote, box.maxLength > 0 ? box.maxLength : 4000);
  if (text === null) return "no-room";
  // React hears a change only when the value is set through the element's own setter and an input event follows.
  Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, "value")?.set?.call(box, text);
  box.dispatchEvent(new Event("input", { bubbles: true }));
  box.focus();
  box.setSelectionRange(text.length, text.length);
  box.scrollTop = box.scrollHeight;
  return null;
}
