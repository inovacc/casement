/**
 * @vitest-environment jsdom
 */

// What the page tells Casement of its password and code fields (`adjust/inject/secret-fields.js`), run in jsdom.

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import script from "../../adjust/inject/secret-fields.js?raw";

const told: string[] = [];
const page = window as unknown as { __casementTold?: (word: string) => void };

const field = (selector: string) => document.querySelector<HTMLInputElement>(selector)!;
function type(selector: string, value: string): void {
  field(selector).value = value;
  field(selector).dispatchEvent(new Event("input", { bubbles: true, composed: true }));
}

describe("the fields for a password or a code", () => {
  const listeners: [string, EventListener, boolean | undefined][] = [];

  beforeEach(() => {
    vi.useFakeTimers();
    told.length = 0;
    page.__casementTold = (word) => void told.push(word);
    document.body.innerHTML = `<input id="user"><input id="pass" type="password"><input id="code" autocomplete="one-time-code">`;
    const add = window.addEventListener.bind(window);
    window.addEventListener = ((name: string, run: EventListener, capture?: boolean) => {
      listeners.push([name, run, capture]);
      add(name, run, capture);
    }) as typeof window.addEventListener;
    new Function(script)();
    window.addEventListener = add;
  });
  afterEach(() => {
    for (const [name, run, capture] of listeners.splice(0)) window.removeEventListener(name, run, capture);
    vi.useRealTimers();
  });

  it("tells that one holds something, never what, and that none does any more", () => {
    type("#user", "ana");
    expect(told).toEqual([]);
    type("#pass", "i");
    type("#pass", "inventado");
    expect(told).toEqual(["1"]);
    vi.advanceTimersByTime(2000);
    expect(told).toEqual(["1", "1", "1"]);
    type("#pass", "");
    vi.advanceTimersByTime(1000);
    expect(told[told.length - 1]).toBe("0");
    vi.advanceTimersByTime(5000);
    expect(told).toHaveLength(4);
  });

  it("goes on when the password is shown as text, and ends when the field leaves the page", () => {
    type("#pass", "in");
    field("#pass").type = "text";
    vi.advanceTimersByTime(1000);
    expect(told[told.length - 1]).toBe("1");
    type("#pass", "");
    vi.advanceTimersByTime(1000);
    type("#pass", "otra");
    expect(told[told.length - 1]).toBe("1");
    field("#pass").remove();
    vi.advanceTimersByTime(1000);
    expect(told[told.length - 1]).toBe("0");
  });

  it("goes on while any of them holds something", () => {
    type("#pass", "in");
    type("#code", "123");
    type("#pass", "");
    vi.advanceTimersByTime(1000);
    expect(told).toEqual(["1", "1"]);
    type("#code", "");
    vi.advanceTimersByTime(1000);
    expect(told[told.length - 1]).toBe("0");
  });

  it("tells of a code, and ends when the page goes", () => {
    type("#code", "123");
    window.dispatchEvent(new Event("pagehide"));
    expect(told).toEqual(["1", "0"]);
  });

  it("finds a way to Casement that came after it, and does without one", () => {
    delete page.__casementTold;
    type("#pass", "in");
    expect(told).toEqual([]);
    page.__casementTold = (word) => void told.push(word);
    vi.advanceTimersByTime(1000);
    expect(told).toEqual(["1"]);
  });
});
