/**
 * @vitest-environment jsdom
 * @vitest-environment-options {"url": "https://www.linkedin.com/messaging/thread/new/"}
 */
// An earlier application's LinkedIn inbox reader (`adjust/linkedin/inbox/inbox.js`, copied at 6210583) run the way Casement
// runs it (`adjust.rs` `linkedin_inbox`: a pack whose sleep waits) over its invented fixture, in jsdom.
import { expect, it } from "vitest";
import inbox from "../../adjust/linkedin/inbox/inbox.js?raw";
import html from "./inbox.html?raw";
import expected from "./inbox.expected.json";

it("reads the conversation list: participants, time, preview, unread and label, nothing opened", async () => {
  document.documentElement.innerHTML = html.replace(/^[\s\S]*?<html[^>]*>/i, "").replace(/<\/html>[\s\S]*$/i, "");
  const pack = "var pack = { sleep: function () { return Promise.resolve(); } };";
  const v = JSON.parse(JSON.stringify(await new Function(`${pack}\nreturn (\n${inbox}\n);`)()));
  expect(v.state).toBe("ok");
  expect(v.items).toEqual(expected.items);
  expect(v.unread_total).toBe(2);
});