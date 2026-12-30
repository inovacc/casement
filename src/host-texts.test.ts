import { afterEach, expect, test } from "vitest";
import { setHostLocale, withSourceWords } from "./host-texts";

afterEach(() => setHostLocale("en"));

test("a source says what it is in the person's language, and an answer with none is left alone", () => {
  setHostLocale("es");
  const answer = { kind: "text", references: [{ id: "1", kind: "page" }, { id: "2", kind: "email" }, { id: "3", kind: "sheet" }] };
  expect(withSourceWords(answer).references.map((r) => r.kind)).toEqual(["Página web", "Correo", "sheet"]);
  expect(withSourceWords(answer).kind).toBe("text");
  const plain = { kind: "text" };
  expect(withSourceWords(plain)).toBe(plain);
});
