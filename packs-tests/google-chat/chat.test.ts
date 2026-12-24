/**
 * @vitest-environment jsdom
 * @vitest-environment-options {"url": "https://chat.google.com/app/home"}
 */
// The two readers of Google Chat's page (`adjust/google-chat/list.js`, `read.js`), run in jsdom over hand-made pages in the
// shape seen in the live page on 2026-12-23 and 2026-12-24: a conversation has two rows and only one carries its name; a
// message is a group whose sender's name sits in the element that carries the message's id, and whose text is elsewhere.
import { afterEach, beforeAll, describe, expect, it } from "vitest";
import list from "../../adjust/google-chat/list.js?raw";
import read from "../../adjust/google-chat/read.js?raw";

type Group = { id: string; label: string };
type Message = { id: string; member: string; name: string; at: number; text: string };
const groups = () => new Function(`return ${list}`)() as Group[];
const messages = () => new Function(`return ${read}`)() as Message[];

// jsdom has no `innerText`; the page's engine has. The text content stands for it here.
beforeAll(() => {
  Object.defineProperty(HTMLElement.prototype, "innerText", {
    configurable: true,
    get() {
      return (this as HTMLElement).textContent ?? "";
    },
  });
});

afterEach(() => {
  document.body.innerHTML = "";
});

const row = (group: string, inner: string) => `<div role="listitem" data-group-id="${group}">${inner}</div>`;
const buttons = `<button aria-label="Open in a pop-up"></button><button aria-label="Options"></button>`;

describe("the conversations the page lists", () => {
  it("takes the name of a conversation from the row that carries it, not from the row's text", () => {
    document.body.innerHTML =
      row("dm/aaa111", `<div data-name="Ada Lovelace"></div><div aria-label="Away">Away</div>Ada Lovelace${buttons}`) +
      row("dm/aaa111", `a preview of the last message${buttons}`);
    expect(groups()).toEqual([{ id: "dm/aaa111", label: "Ada Lovelace" }]);
  });

  it("takes the name when the row without it comes first", () => {
    document.body.innerHTML = row("space/bbb222", `a preview${buttons}`) + row("space/bbb222", `<div data-name="Team room"></div>`);
    expect(groups()).toEqual([{ id: "space/bbb222", label: "Team room" }]);
  });

  it("gives an empty label, never the glued text, when no row carries a name", () => {
    document.body.innerHTML = row("dm/ccc333", `AwayGrace HopperOpen in a pop-upOptions${buttons}`);
    expect(groups()).toEqual([{ id: "dm/ccc333", label: "" }]);
  });

  it("leaves out a row that is not a conversation, and answers none on an empty page", () => {
    expect(groups()).toEqual([]);
    document.body.innerHTML = row("other/ddd444", `<div data-name="Not a conversation"></div>`);
    expect(groups()).toEqual([]);
  });
});

const message = (id: string, inner: string) => `<div role="group" data-id="${id}" data-user-id="1">${inner}</div>`;
const sender = (id: string, name: string) =>
  `<span role="presentation" data-message-id="${id}" data-name="${name}" data-member-id="user/human/42">${name}</span>`;
const time = (ms: number) => `<span data-absolute-timestamp="${ms}"></span><span data-absolute-timestamp="${ms}"></span>`;

describe("the messages a conversation's page has drawn", () => {
  it("takes the text of a message, not the sender's name", () => {
    document.body.innerHTML = message("m1", `${sender("m1", "Ada Lovelace")}${time(1750000000000)}<div data-ia="1"> see you at 9 </div>`);
    expect(messages()).toEqual([{ id: "m1", member: "user/human/42", name: "Ada Lovelace", at: 1750000000000, text: "see you at 9" }]);
  });

  it("gives an empty text to a message that has no text element, so that it is not kept with a name as its text", () => {
    document.body.innerHTML = message("m2", `${sender("m2", "Ada Lovelace")}${time(1600000000000)}<img alt="">`);
    expect(messages()).toEqual([{ id: "m2", member: "user/human/42", name: "Ada Lovelace", at: 1600000000000, text: "" }]);
  });

  it("gives no time and no name to a group that has neither, and answers none on a page without messages", () => {
    expect(messages()).toEqual([]);
    document.body.innerHTML = message("m3", `<div data-ia="1">alone</div>`);
    expect(messages()).toEqual([{ id: "m3", member: "", name: "", at: 0, text: "alone" }]);
  });

  it("does not take an element that is not a message group", () => {
    document.body.innerHTML = `<div data-id="x"><div data-ia="1">not a group</div></div><span role="group" data-id="y"></span>`;
    expect(messages()).toEqual([]);
  });
});
