/**
 * @vitest-environment jsdom
 * @vitest-environment-options {"url": "https://www.linkedin.com/messaging/thread/2-AbCd%3D%3D/"}
 */
// `adjust/linkedin/inbox/thread.js` over an invented thread: each message with its date, sender, time, text and links.
import { expect, it, vi } from "vitest";
import thread from "../../adjust/linkedin/inbox/thread.js?raw";
import html from "./thread.html?raw";

it("reads an open conversation whole, the sender and date carried over each group", async () => {
  vi.useFakeTimers();
  document.documentElement.innerHTML = html.replace(/^[\s\S]*?<html[^>]*>/i, "").replace(/<\/html>[\s\S]*$/i, "");
  const t = new Function("window", `${thread}\nreturn casementThread(window);`)(window);
  const p = t.read();
  await vi.runAllTimersAsync();
  const v = await p;
  vi.useRealTimers();
  expect(v.thread_id).toBe("2-AbCd==");
  expect(v.title).toBe("Ana Exemplo");
  expect(v.profiles).toEqual(["https://www.linkedin.com/in/ana-exemplo/"]);
  expect(v.messages).toEqual([
    { date: "Oct 15", sender: "Ana Exemplo", time: "3:41 PM", text: "Oi, tudo bem? Vaga de engenharia." },
    { date: "Oct 15", sender: "Ana Exemplo", time: "3:41 PM", text: "Detalhes aqui", links: ["https://example.test/vaga"] },
    { date: "Oct 15", sender: "Você", time: "4:02 PM", text: "Obrigado, tenho interesse." },
  ]);
});