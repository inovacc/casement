import { describe, expect, it } from "vitest";
import { AS_USAGE, parseAccount } from "./accounts";
import type { AppRow } from "./sites";

const apps: AppRow[] = [
  { id: "browser", name: "Browser" },
  { id: "whatsapp", name: "WhatsApp" },
  { id: "teams", name: "Teams" },
  { id: "gmail", name: "Gmail" },
  { id: "youtube", name: "YouTube" },
];

describe("/app <name> as <account> [address]", () => {
  it("opens an app in the account named after `as`", () => {
    expect(parseAccount("whatsapp as work", apps)).toEqual({ kind: "open", target: { app: "whatsapp", label: "WhatsApp", words: "" }, account: "work" });
    expect(parseAccount("Teams AS Corporate", apps)).toEqual({ kind: "open", target: { app: "teams", label: "Teams", words: "" }, account: "Corporate" });
    expect(parseAccount("teams  as   corporate", apps)).toMatchObject({ kind: "open", account: "corporate" });
  });

  it("keeps an address, or a site's search words, after the account", () => {
    expect(parseAccount("teams as corporate https://teams.microsoft.com/v2/", apps)).toEqual({
      kind: "open",
      target: { app: "teams", label: "Teams", address: "https://teams.microsoft.com/v2/", words: "" },
      account: "corporate",
    });
    expect(parseAccount("gmail as work from:b3", apps)).toEqual({
      kind: "open",
      target: { app: "gmail", label: "Gmail", address: "https://mail.google.com/mail/u/0/#search/from%3Ab3", words: "from:b3" },
      account: "work",
    });
  });

  it("asks for the account when `as` has none", () => {
    expect(parseAccount("whatsapp as", apps)).toBe(AS_USAGE);
    expect(parseAccount("whatsapp as   ", apps)).toBe(AS_USAGE);
  });

  it("treats `as` as the account word only right after the app's name", () => {
    expect(parseAccount("youtube cats as pets", apps)).toBeNull();
    expect(parseAccount("gmail from:b3 as work", apps)).toBeNull();
    expect(parseAccount("gmail assets", apps)).toBeNull();
    expect(parseAccount("gmail", apps)).toBeNull();
    expect(parseAccount("tiktok as work", apps)).toBeNull();
    expect(parseAccount("", apps)).toBeNull();
  });
});

describe("/app <name> account …", () => {
  it("hands the words after `account` to the accounts command with the app's id", () => {
    expect(parseAccount("gmail account add Corporate", apps)).toEqual({ kind: "manage", label: "Gmail", args: "gmail account add Corporate" });
    expect(parseAccount("WhatsApp account rename work The Job", apps)).toEqual({ kind: "manage", label: "WhatsApp", args: "whatsapp account rename work The Job" });
    expect(parseAccount("teams account remove work", apps)).toEqual({ kind: "manage", label: "Teams", args: "teams account remove work" });
  });

  it("lists the accounts when no verb follows", () => {
    expect(parseAccount("whatsapp account", apps)).toEqual({ kind: "manage", label: "WhatsApp", args: "whatsapp account list" });
    expect(parseAccount("whatsapp account   ", apps)).toEqual({ kind: "manage", label: "WhatsApp", args: "whatsapp account list" });
  });

  it("is the word `account` only, not a word that starts with it", () => {
    expect(parseAccount("gmail accounting", apps)).toBeNull();
    expect(parseAccount("gmail accounts add x", apps)).toBeNull();
    expect(parseAccount("youtube cats account", apps)).toBeNull();
  });
});
