import { expect, test } from "vitest";
import { afterEach } from "vitest";
import { setHostLocale } from "./host-texts";
import { appMentions } from "./mentions";

afterEach(() => setHostLocale("en"));

test("an application is offered by its name and goes into the question as the id the commands take", () => {
  expect(appMentions([{ id: "teams", name: "Microsoft Teams", category: "work" }])).toEqual([
    { id: "app:teams", kind: "resource", name: "Microsoft Teams", insert: "teams", origin: "work" },
  ]);
});

test("the kind is said in the panel's language, and a kind with no word as it is", () => {
  const kinds = () => appMentions([{ id: "teams", name: "Teams", category: "work" }, { id: "x", name: "X", category: "new-kind" }]).map((m) => m.origin);
  setHostLocale("es");
  expect(kinds()).toEqual(["trabajo", "new-kind"]);
  setHostLocale("pt-BR");
  expect(kinds()).toEqual(["trabalho", "new-kind"]);
});
