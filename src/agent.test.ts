import { describe, expect, it, vi } from "vitest";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn() }));

import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type { HostCommand, NoteEvent, PanelHost } from "lumi";
import { agentLines, answerLine, CANCELLED, dialogRefusal, helpText, limited, shownOf, TIMED_OUT } from "./agent";
import { showTechnical } from "./errors";
import { withWorking, workingNotes } from "./working";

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

describe("what the panel shows of a program's answer", () => {
  const counted = (n: number) => `(${n} ${n === 1 ? "line" : "lines"} of data, only in the program's answer; /debug on shows them here)`;

  it("keeps the sentences and counts the lines of data", () => {
    const sample = '{"host":{"size":[1504,933],"at":[0,76]},"page":{"y":0}}';
    const look = ["Looked at localhost/plan.html for 2500 ms.", sample, sample, "Screenshots: D:\\casement\\agent\\look-b.png"].join("\n");
    expect(shownOf(look)).toBe(`Looked at localhost/plan.html for 2500 ms.\nScreenshots: D:\\casement\\agent\\look-b.png\n${counted(2)}`);
  });
  it("counts data written over several lines, whole or cut", () => {
    const place = JSON.stringify({ Id: "ShellExcelOnline", links: ["a", "b"] }, null, 2);
    expect(shownOf(`$.links[3] of call 38257:\n${place}\nThe end.`)).toBe(`$.links[3] of call 38257:\nThe end.\n${counted(7)}`);
    const cut = "[cut: 40000 characters of 449454; ask for a place inside it]";
    expect(shownOf(`$ of call 38257:\n{\n  "Id": "Shell\n${cut}`)).toBe(`$ of call 38257:\n${cut}\n${counted(2)}`);
  });
  it("counts the same with Windows line ends", () => {
    const place = JSON.stringify({ Id: "ShellExcelOnline" }, null, 2).replace(/\n/g, "\r\n");
    expect(shownOf(`$ of call 38257:\r\n${place}\r\nThe end.`)).toBe(`$ of call 38257:\nThe end.\n${counted(3)}`);
  });
  it("says what follows a block that never closes", () => {
    expect(shownOf("{\nPermission denied")).toBe(`Permission denied\n${counted(1)}`);
    expect(shownOf('[\n  1,\nThe page closed.\nTry again.')).toBe(`The page closed.\nTry again.\n${counted(2)}`);
  });
  it("shows the plain value a page gave, and counts one that is data itself", () => {
    expect(shownOf('{"value":"no esta"}')).toBe("no esta");
    expect(shownOf('{"value":32}')).toBe("32");
    expect(shownOf(JSON.stringify({ value: JSON.stringify({ rows: 32 }) }))).toBe(counted(1));
  });
  it("leaves sentences as they are, with braces or empty", () => {
    for (const text of ["Use /tab run [@<app>] <js>.", "[cut: 1 of 2]", "{ not data", "one\n\ntwo", ""]) expect(shownOf(text)).toBe(text);
  });
});

describe("a program's line in the chat", () => {
  /** Hands `line` in as the Rust side does; gives the notes drawn and the answer the program got. */
  const hand = async (line: string): Promise<{ notes: string[]; reply: unknown }> => {
    const notes: string[] = [];
    let reply: unknown;
    let settled = () => {};
    const done = new Promise<void>((resolve) => (settled = resolve));
    vi.mocked(listen).mockResolvedValue(() => {});
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === "agent_waiting") return [1];
      if (command === "agent_take") return line;
      if (command === "agent_reply") {
        reply = (args as { text: string }).text;
        settled();
      }
      return undefined;
    });
    const run = () => '{"value":"{\\"draft\\":0}"}';
    const host = { commands: ["tab", "learn", "diagnose", "calls", "mail"].map((name) => withWorking({ name, aliases: [], run } as unknown as HostCommand)) } as unknown as PanelHost;
    const drawn = (event: NoteEvent) => void (event.kind === "show" && notes.push(event.note.text));
    const offWorking = workingNotes(drawn);
    const off = agentLines(host, drawn);
    await done;
    off();
    offWorking();
    return { notes, reply };
  };
  const answer = '{"value":"{\\"draft\\":0}"}';

  it("draws nothing for code run in a page, its reading, its recording or its calls, and answers the program whole", async () => {
    for (const line of ["/tab run @chatgpt document.querySelector('a').click()", "/tab text 3 from 8000", "/TAB look", '/learn script [{"op":"click","selector":"a"}]', "/diagnose @jira 12", "/calls show 3"]) {
      expect(await hand(line)).toEqual({ notes: [], reply: answer });
    }
  });
  it("draws the other lines, and the page work too with /debug on", async () => {
    for (const line of ["/mail sync", "/tab reload @chatgpt", "/tab new"]) {
      const { notes } = await hand(line);
      expect(notes).toHaveLength(2);
      expect(notes[0]).toContain("Working on");
      expect(notes[1]).toContain(line);
    }
    showTechnical(true);
    try {
      expect((await hand("/tab run 1+1")).notes[1]).toContain("/tab run 1+1");
    } finally {
      showTechnical(false);
    }
  });
});

describe("/help through the agent channel", () => {
  const host = {
    commands: [
      { name: "mail", aliases: [], run: () => "" },
      { name: "kb", aliases: ["knowledge"], run: () => "" },
    ],
  } as unknown as PanelHost;

  it("opens the key card for `/setup`, and does not know the word where the host has no card", async () => {
    const openSetup = vi.fn();
    const host = { commands: [], openSetup } as unknown as PanelHost;
    expect(await answerLine(host, "/setup")).toContain("Only the person writes the key");
    expect(openSetup).toHaveBeenCalledTimes(1);
    expect(helpText(host)).toContain("/setup");
    expect(await answerLine({ commands: [] } as unknown as PanelHost, "/setup")).toContain("Unknown command");
  });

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
    expect(await answerLine(withUsage, "/help agent")).toBe("/agent status | /agent cancel <n> | /agent clean [confirm]");
    expect(await answerLine(withUsage, "/help nope")).toBe(`Unknown command /nope. ${helpText(withUsage)}`);
  });
  it("is what an unknown command is answered with", async () => {
    expect(await answerLine(host, "/nope")).toBe(`Unknown command /nope. ${helpText(host)}`);
  });
});
