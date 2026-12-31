import { afterEach, expect, test } from "vitest";
import { codeWords } from "./code-words";
import { setHostLocale } from "./host-texts";

afterEach(() => setHostLocale("en"));

test("a code is a sentence in the language in use", () => {
  expect(codeWords("page.none")).toBe("No page is open to read.");
  setHostLocale("es");
  expect(codeWords("page.none")).toBe("No hay ninguna página abierta que leer.");
  setHostLocale("pt-BR");
  expect(codeWords("page.none")).toBe("Não há nenhuma página aberta para ler.");
});

test("a code with no sentence of its own takes its family's", () => {
  expect(codeWords("page.frame_unproven")).toBe("The work on the page did not finish.");
});

test("a code of no known family is left to the panel, which shows it alone", () => {
  for (const code of ["", "none", "other.thing", ".none", "toString.x", "constructor"]) expect(codeWords(code)).toBeUndefined();
});
test("a missing key names the command that adds it", () => {
  for (const locale of ["en", "es", "pt-BR"] as const) {
    setHostLocale(locale);
    expect(codeWords("transport.no_credential")).toContain("/setup");
  }
});

