import { describe, expect, it } from "vitest";
import { quickQuestions } from "./quick";

describe("quick questions", () => {
  it("speaks the person's language and stays short", () => {
    expect(quickQuestions("es-BR")[0]).toBe("¿Qué dice esta página?");
    expect(quickQuestions("pt-BR")[0]).toBe("O que diz esta página?");
    expect(quickQuestions("de-DE")[0]).toBe("What does this page say?");
    for (const lang of ["es", "pt", "en"]) {
      const qs = quickQuestions(lang);
      expect(qs.length).toBeGreaterThan(0);
      for (const q of qs) expect(q.length).toBeLessThanOrEqual(48);
    }
  });
});