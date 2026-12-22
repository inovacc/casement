import { describe, expect, it, vi } from "vitest";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn() }));

import type { PanelHost } from "lumi";
import { answerLine, CANCELLED, dialogRefusal, helpText, limited, TIMED_OUT } from "./agent";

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

describe("a command that opens a file dialog, from the agent channel", () => {
  const run = vi.fn(() => "opened");
  const host = { commands: [{ name: "google", aliases: [], run }] } as unknown as PanelHost;

  it("is refused at once with the form that names the file", async () => {
    expect(await answerLine(host, "/google cliente")).toContain("/google cliente <path");
    expect(await answerLine(host, "/google  Client ")).toContain("/google cliente <path");
    expect(run).not.toHaveBeenCalled();
  });
  it("runs when the file is named, and other verbs run as before", async () => {
    expect(dialogRefusal("google", "cliente C:\\a\\x.json")).toBeUndefined();
    expect(dialogRefusal("google", "estado")).toBeUndefined();
    expect(await answerLine(host, "/google estado")).toBe("opened");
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
  it("says one command's usage, by name, alias or with its slash, and says when the name is unknown", async () => {
    const withUsage = {
      commands: [
        { name: "mail", aliases: [], usage: "/mail | /mail sync", run: () => "" },
        { name: "kb", aliases: ["knowledge"], usage: "/kb list", run: () => "" },
        { name: "bare", aliases: [], usage: "", run: () => "" },
      ],
    } as unknown as PanelHost;
    expect(await answerLine(withUsage, "/help mail")).toBe("/mail | /mail sync");
    expect(await answerLine(withUsage, "/help /KB extra words")).toBe("/kb list");
    expect(await answerLine(withUsage, "/help knowledge")).toBe("/kb list");
    expect(await answerLine(withUsage, "/help bare")).toBe("/bare states no usage.");
    expect(await answerLine(withUsage, "/help agent")).toBe("/agent status | /agent cancel <n>");
    expect(await answerLine(withUsage, "/help nope")).toBe(`Unknown command /nope. ${helpText(withUsage)}`);
  });
  it("is what an unknown command is answered with", async () => {
    expect(await answerLine(host, "/nope")).toBe(`Unknown command /nope. ${helpText(host)}`);
  });
});
