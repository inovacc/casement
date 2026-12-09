import { describe, expect, it } from "vitest";
import { LOCK_AS_USAGE, LOCK_USAGE, parseLock } from "./lock";
import type { AppRow } from "./sites";

const apps: AppRow[] = [
  { id: "browser", name: "Browser" },
  { id: "whatsapp", name: "WhatsApp" },
  { id: "teams", name: "Teams" },
  { id: "gmail", name: "Gmail" },
  { id: "google-chat", name: "Google Chat" },
  { id: "pinterest", name: "Pinterest" },
];

describe("/lock <app> [as <account>]", () => {
  it("locks an app's default account, or the account named after `as`", () => {
    expect(parseLock("whatsapp", apps)).toEqual({ kind: "lock", app: "whatsapp", label: "WhatsApp" });
    expect(parseLock("  WhatsApp  ", apps)).toEqual({ kind: "lock", app: "whatsapp", label: "WhatsApp" });
    expect(parseLock("whatsapp as work", apps)).toEqual({ kind: "lock", app: "whatsapp", label: "WhatsApp", account: "work" });
    expect(parseLock("Teams AS Corporate", apps)).toEqual({ kind: "lock", app: "teams", label: "Teams", account: "Corporate" });
  });

  it("keeps an account's name whole, spaces included", () => {
    expect(parseLock("gmail as Google  Corporate", apps)).toEqual({ kind: "lock", app: "gmail", label: "Gmail", account: "Google Corporate" });
    expect(parseLock("google chat as work", apps)).toEqual({ kind: "lock", app: "google-chat", label: "Google Chat", account: "work" });
  });

  it("asks for the account when `as` has none, and refuses any other word after the name", () => {
    expect(parseLock("whatsapp as", apps)).toBe(LOCK_AS_USAGE);
    expect(parseLock("whatsapp as   ", apps)).toBe(LOCK_AS_USAGE);
    expect(parseLock("whatsapp work", apps)).toContain("only “as <account>” follows");
    expect(parseLock("whatsapp assets", apps)).toContain("only “as <account>” follows");
  });

  it("says when the app is unknown, and that the Browser cannot be locked", () => {
    expect(parseLock("tiktok", apps)).toContain("couldn't find “tiktok”");
    expect(parseLock("browser", apps)).toContain("Browser has no accounts");
    expect(parseLock("off browser", apps)).toContain("Browser has no accounts");
  });

  it("gives the usage for nothing at all", () => {
    expect(parseLock("", apps)).toBe(LOCK_USAGE);
    expect(parseLock("   ", apps)).toBe(LOCK_USAGE);
  });
});

describe("/lock off, unlock, list and pin", () => {
  it("opens the PIN form for off and unlock, with the app and account", () => {
    expect(parseLock("off whatsapp", apps)).toEqual({ kind: "off", app: "whatsapp", label: "WhatsApp" });
    expect(parseLock("OFF whatsapp as work", apps)).toEqual({ kind: "off", app: "whatsapp", label: "WhatsApp", account: "work" });
    expect(parseLock("unlock teams as Corporate", apps)).toEqual({ kind: "unlock", app: "teams", label: "Teams", account: "Corporate" });
    expect(parseLock("unlock whatsapp", apps)).toEqual({ kind: "unlock", app: "whatsapp", label: "WhatsApp" });
  });

  it("needs an app after off and unlock", () => {
    expect(parseLock("off", apps)).toBe(LOCK_USAGE);
    expect(parseLock("unlock", apps)).toBe(LOCK_USAGE);
    expect(parseLock("unlock nobody", apps)).toContain("couldn't find");
  });

  it("lists the locked accounts, and only with nothing after `list`", () => {
    expect(parseLock("list", apps)).toEqual({ kind: "list" });
    expect(parseLock("LIST", apps)).toEqual({ kind: "list" });
    expect(parseLock("list whatsapp", apps)).toBe(LOCK_USAGE);
  });

  it("sets or changes the PIN with `pin`, removes it with `pin off`, and takes no PIN in the text", () => {
    expect(parseLock("pin", apps)).toEqual({ kind: "pin" });
    expect(parseLock("PIN off", apps)).toEqual({ kind: "clear" });
    // a PIN typed after the word is not read: the line is refused, so a PIN typed in the box is not taken as one
    const typed = ["1", "2", "3", "4"].join("");
    expect(parseLock(`pin ${typed}`, apps)).toBe(LOCK_USAGE);
    expect(JSON.stringify(parseLock(`pin ${typed}`, apps))).not.toContain(typed);
  });

  it("reads the word `pin` whole: an app whose name starts with it is an app", () => {
    expect(parseLock("pinterest", apps)).toEqual({ kind: "lock", app: "pinterest", label: "Pinterest" });
  });
});
