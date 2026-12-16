import { describe, expect, it, vi } from "vitest";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn() }));

import type { PanelHost } from "lumi";
import { answerLine, CANCELLED, helpText, limited, TIMED_OUT } from "./agent";

const never = new Promise<void>(() => {});

describe("a line's time limit and its cancel", () => {
  it("gives the answer when it comes first", async () => {
    expect(await limited(Promise.resolve("ok"), 1000, never)).toBe("ok");
  });
  it("gives the time-out when the work outlasts the limit", async () => {
    expect(await limited(new Promise<string>(() => {}), 5, never)).toBe(TIMED_OUT);
  });
  it("gives the cancel when it comes first", async () => {
    expect(await limited(new Promise<string>(() => {}), 1000, Promise.resolve())).toBe(CANCELLED);
  });
});

describe("/help through the agent channel", () => {
  const host = {
    commands: [
      { name: "mail", aliases: [], run: () => "" },
      { name: "kb", aliases: ["knowledge"], run: () => "" },
    ],
  } as unknown as PanelHost;

  it("names the host's commands and the channel's own", async () => {
    const help = await answerLine(host, "/help");
    expect(help).toContain("/kb");
    expect(help).toContain("/mail");
    expect(help).toContain("/agent cancel <n>");
  });
  it("is what an unknown command is answered with", async () => {
    expect(await answerLine(host, "/nope")).toBe(`Unknown command /nope. ${helpText(host)}`);
  });
});
