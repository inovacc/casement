// The labels of the vault's card were once committed with one same word in place of "Account", "User name" and "Password".
import { expect, it } from "vitest";
import { VAULT } from "./vault-texts";

it("names each field of the vault's card with a word of its own, in every language", () => {
  for (const [locale, words] of Object.entries(VAULT)) {
    const said = Object.values(words);
    expect(new Set(said).size, locale).toBe(said.length);
  }
});
