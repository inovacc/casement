// The card of one value the person writes for a page (`page-value.tsx`): a press before the box, the value to the Rust side only, the box
// emptied after every try, and the card gone when its request ends.
import { act, createElement } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));

import { invoke } from "@tauri-apps/api/core";
import { CARDS } from "./card-texts";
import { hostLocale } from "./host-texts";
import { cardOpens } from "./one-card";
import { endPageValue, openPageValue, PageValue } from "./page-value";

const t = CARDS[hostLocale()].value;
const ASK = { id: "7", kind: "one_time_code", site: "portal.test", seconds: 300 } as const;
let root: Root;

const card = () => document.querySelector<HTMLFormElement>("form.vault-login");
const box = () => document.querySelector<HTMLInputElement>("form.vault-login input");
const press = (words: string) => act(async () => {
  const button = [...document.querySelectorAll("button")].find((b) => b.textContent === words);
  if (!button) throw new Error(`no button "${words}"`);
  button.click();
});
/** Opens the card, presses for the box and writes in it. */
const write = async (value: string) => {
  await act(() => openPageValue(ASK));
  await press(t.write);
  box()!.value = value;
};
const calls = (command: string) => vi.mocked(invoke).mock.calls.filter(([name]) => name === command).map(([, args]) => args);

beforeEach(async () => {
  (globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
  Element.prototype.scrollIntoView = vi.fn();
  vi.mocked(invoke).mockReset().mockResolvedValue(undefined);
  document.body.innerHTML = '<div class="lumi-messages"></div><div id="host"></div>';
  root = createRoot(document.getElementById("host")!);
  await act(async () => root.render(createElement(PageValue)));
});
afterEach(async () => {
  await act(async () => root.unmount());
  vi.useRealTimers();
});

describe("the card of one value for a page", () => {
  it("shows the site and no box until the person presses for it", async () => {
    await act(() => openPageValue(ASK));
    expect(card()?.textContent).toContain("portal.test");
    expect(card()?.textContent).toContain(t.asks.one_time_code);
    expect(box()).toBeNull();
    await press(t.write);
    expect(box()?.type).toBe("password");
  });

  it("gives the value to the request it was asked for, once, and closes", async () => {
    await write("made-up-1");
    await press(t.put);
    expect(calls("page_value_put")).toEqual([{ id: "7", value: "made-up-1" }]);
    expect(calls("page_value_drop")).toEqual([]);
    expect(card()).toBeNull();
  });

  it("says in words why the page did not take it, and keeps no value", async () => {
    vi.mocked(invoke).mockRejectedValueOnce("companion.value_page_changed");
    await write("made-up-1");
    await press(t.put);
    expect(card()).toBeNull();
    expect(document.body.textContent).toContain(t.ended["companion.value_page_changed"]);
    expect(document.body.innerHTML).not.toContain("made-up-1");
  });

  it("stays open with an empty box when the value was refused before the page was tried", async () => {
    vi.mocked(invoke).mockRejectedValueOnce("Write between 1 and 1024 characters.");
    await write("made-up-1");
    await press(t.put);
    expect(box()?.value).toBe("");
  });

  it("closes when its request ends, and not when another one does", async () => {
    await write("made-up-1");
    await act(async () => endPageValue("6"));
    expect(card()).not.toBeNull();
    await act(async () => endPageValue("7"));
    expect(card()).toBeNull();
  });

  it("gives the request up on Cancel, when another card opens and when its time is over", async () => {
    await write("made-up-1");
    await press(CARDS[hostLocale()].cancel);
    await act(() => openPageValue(ASK));
    await act(async () => cardOpens("lock"));
    expect(card()).toBeNull();
    vi.useFakeTimers();
    await act(async () => { void openPageValue(ASK); });
    await act(async () => { vi.advanceTimersByTime(ASK.seconds * 1000); });
    expect(card()).toBeNull();
    expect(calls("page_value_drop")).toEqual([{ id: "7" }, { id: "7" }, { id: "7" }]);
    expect(calls("page_value_put")).toEqual([]);
  });
});
