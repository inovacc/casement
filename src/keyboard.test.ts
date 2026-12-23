// An answer that arrives while a PIN is being typed must not send the rest of it to the message box.
import { beforeEach, describe, expect, it } from "vitest";
import { keepKeyboardInField } from "./keyboard";

keepKeyboardInField();

describe("the keyboard", () => {
  let box: HTMLTextAreaElement;
  let pin: HTMLInputElement;
  let send: HTMLButtonElement;

  beforeEach(() => {
    document.body.innerHTML = '<textarea></textarea><form><input type="password"><button type="button">Send</button></form>';
    box = document.querySelector("textarea")!;
    pin = document.querySelector("input")!;
    send = document.querySelector("button")!;
  });

  it("stays in the field where a person is typing", () => {
    pin.focus();
    box.focus();
    expect(document.activeElement).toBe(pin);
  });

  it("goes to the message box from anywhere else", () => {
    box.focus();
    expect(document.activeElement).toBe(box);
    send.focus();
    box.focus();
    expect(document.activeElement).toBe(box);
    pin.type = "checkbox";
    pin.focus();
    box.focus();
    expect(document.activeElement).toBe(box);
  });

  it("goes to the message box once the field is left or gone", () => {
    pin.focus();
    pin.blur();
    box.focus();
    expect(document.activeElement).toBe(box);
    pin.focus();
    pin.form!.remove();
    box.focus();
    expect(document.activeElement).toBe(box);
  });

  it("goes to a field that asks for it", () => {
    box.focus();
    pin.focus();
    expect(document.activeElement).toBe(pin);
  });
});
