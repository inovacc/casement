import { expect, test } from "vitest";
import { appMentions } from "./mentions";

test("an application is offered by its name and goes into the question as the id the commands take", () => {
  expect(appMentions([{ id: "teams", name: "Microsoft Teams", category: "work" }])).toEqual([
    { id: "app:teams", kind: "resource", name: "Microsoft Teams", insert: "teams", origin: "work" },
  ]);
});
