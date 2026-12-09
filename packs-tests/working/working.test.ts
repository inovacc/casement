// The working note shown while a host command runs (`src/working.ts`).
import { describe, expect, it, vi } from "vitest";

vi.mock("@tauri-apps/api/event", () => ({ listen: () => Promise.resolve(() => {}) }));
vi.mock("lumi", () => ({}));

import { elapsed, withWorking, workingNotes, workingText } from "../../src/working";

describe("a host command shows that it is working", () => {
  it("writes the time and the last step", () => {
    expect(elapsed(65_000)).toBe("1:05");
    expect(workingText("linkedin", 3_000, "Conversation 2 of 9: Ana")).toBe("Working on /linkedin · 0:03\nConversation 2 of 9: Ana");
  });

  it("shows a note while the command runs and takes it away when it answers", async () => {
    const events: { kind: string }[] = [];
    workingNotes((e) => events.push(e));
    let finish: (v: string) => void = () => {};
    const cmd = withWorking({ name: "slow", line: "", usage: "/slow", kind: "action", run: () => new Promise<string>((r) => { finish = r; }) } as never);
    const answer = (cmd as unknown as { run: (a: string) => Promise<string> }).run("");
    expect(events.map((e) => e.kind)).toEqual(["show"]);
    finish("done");
    expect(await answer).toBe("done");
    expect(events[events.length - 1]?.kind).toBe("remove");
  });
});