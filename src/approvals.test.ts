import { afterEach, expect, test } from "vitest";
import { cardOf, type ProposedRow } from "./approvals";
import { setHostLocale } from "./host-texts";

afterEach(() => setHostLocale("en"));

const row: ProposedRow = {
  id: "7",
  version: "v",
  change: "every",
  target: "@gmail new-mail",
  from: { every_minutes: 15, at_start: false, on: true },
  to: { every_minutes: 60, at_start: true, on: true },
  status: "proposed",
  blocked: null,
  decidedAt: null,
  code: null,
  untrusted: false,
};

test("a card says how the job stands and how it would stand, in the person's language, and asks the PIN", () => {
  setHostLocale("es");
  const card = cardOf(row);
  expect(card.changes).toEqual([{ field: "Programación", from: "cada 15 minutos", to: "al abrir Casement y cada 60 minutos" }]);
  expect(card).toMatchObject({ id: "7", version: "v", verb: "Programar", impact: "high", destructive: false, target: "@gmail new-mail" });
  expect(card.notes).toBeUndefined();
  expect(card.cannotConfirm).toBeUndefined();
});

test("a removal is destructive, an off job says so, and a card with no PIN says what is missing", () => {
  const card = cardOf({ ...row, change: "remove", from: { every_minutes: null, at_start: true, on: false }, to: null, blocked: "no_pin", untrusted: true });
  expect(card.changes[0]).toMatchObject({ from: "off (when Casement starts)", to: "not on the schedule" });
  expect(card.destructive).toBe(true);
  expect(card.cannotConfirm).toContain("/lock pin");
  expect(card.notes).toHaveLength(1);
});
