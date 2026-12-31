// A file dropped on the panel (`drop.ts`): an image is handed to the panel, a kept kind starts its command, any other is said.
import type { NoteEvent } from "lumi";
import { beforeEach, describe, expect, it, vi } from "vitest";

const dropped = vi.hoisted(() => ({ on: undefined as ((event: unknown) => Promise<void>) | undefined }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/webview", () => ({
  getCurrentWebview: () => ({ onDragDropEvent: async (on: (event: unknown) => Promise<void>) => { dropped.on = on; return () => {}; } }),
}));

import { invoke } from "@tauri-apps/api/core";
import { dropNotes } from "./drop";

const said: string[] = [];
const handed: File[] = [];
const drop = (...paths: string[]) => dropped.on!({ payload: { type: "drop", paths } });

beforeEach(() => {
  said.length = 0;
  handed.length = 0;
  vi.mocked(invoke).mockReset();
  dropNotes((event: NoteEvent) => { if (event.kind === "show") said.push(event.note.text); }, (image) => handed.push(image));
});

describe("a file dropped on the panel", () => {
  it("is handed to the panel with its name, kind and bytes when it is an image, and nothing is said", async () => {
    vi.mocked(invoke).mockResolvedValue(new Uint8Array([1, 2, 3]).buffer);
    await drop("C:\\my pictures\\a b.PNG", "C:\\c.jpeg");
    expect(vi.mocked(invoke).mock.calls.map(([name, args]) => [name, args])).toEqual([
      ["image_dropped", { path: "C:\\my pictures\\a b.PNG" }],
      ["image_dropped", { path: "C:\\c.jpeg" }],
    ]);
    expect(handed.map((f) => [f.name, f.type, f.size])).toEqual([["a b.PNG", "image/png", 3], ["c.jpeg", "image/jpeg", 3]]);
    expect(said).toEqual([]);
  });

  it("is said, and not handed, when the image is refused", async () => {
    vi.mocked(invoke).mockRejectedValue("The file is not a PNG or a JPEG.");
    await drop("C:\\a.png");
    expect(handed).toEqual([]);
    expect(said).toEqual(["a.png: The file is not a PNG or a JPEG."]);
  });

  it("starts its command when it is kept, and is refused with no command when it is not", async () => {
    vi.mocked(invoke).mockResolvedValue("kept");
    await drop("C:\\minutes.txt", "C:\\tool.exe", "C:\\x.constructor");
    expect(vi.mocked(invoke).mock.calls).toEqual([["kb_knowledge", { args: 'add file "C:\\minutes.txt"' }]]);
    expect(said[0]).toBe("kept");
    expect(said.slice(1).every((text) => text.includes("can be kept"))).toBe(true);
    expect([said.length, handed.length]).toEqual([3, 0]);
  });
});
