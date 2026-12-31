// @vitest-environment node
// Node's `Blob` can be read back as bytes; jsdom's cannot. The microphone, the recorder and the analyser are made up.
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));

import { invoke } from "@tauri-apps/api/core";
import { voice } from "./voice";

/** How loud the made-up microphone is, in steps of 128 from silence. */
let loud = 0;
const track = { stop: vi.fn(), addEventListener: vi.fn() };
const close = vi.fn(async () => {});
const getUserMedia = vi.fn(async () => ({ getTracks: () => [track] }));

class Recorder {
  state = "inactive";
  ondataavailable: (e: { data: Blob }) => void = () => {};
  onstop: () => void = () => {};
  start() {
    this.state = "recording";
  }
  stop() {
    this.state = "inactive";
    queueMicrotask(() => {
      this.ondataavailable({ data: new Blob([new Uint8Array([1, 2, 3])]) });
      this.onstop();
    });
  }
}

class Context {
  state = "running";
  close = close;
  resume = async () => {};
  createMediaStreamSource = () => ({ connect: () => {} });
  createAnalyser = () => ({ fftSize: 4, getByteTimeDomainData: (into: Uint8Array) => into.fill(128 + loud) });
}

beforeEach(() => {
  vi.useFakeTimers();
  vi.mocked(invoke).mockReset();
  track.stop.mockClear();
  close.mockClear();
  loud = 40;
  vi.stubGlobal("navigator", { mediaDevices: { getUserMedia } });
  vi.stubGlobal("MediaRecorder", Recorder);
  vi.stubGlobal("AudioContext", Context);
});
afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

/** A recording that has run long enough for its level to be read. */
async function recording() {
  const level = vi.fn();
  const rec = await voice.start({ level, ended: () => {} });
  vi.advanceTimersByTime(200);
  return { rec, level };
}

const sent = () => vi.mocked(invoke).mock.calls.filter(([command]) => command === "voice_words");

describe("speaking a message", () => {
  it("closes the microphone and gives the words", async () => {
    vi.mocked(invoke).mockResolvedValue("open items");
    const { rec, level } = await recording();
    expect(level).toHaveBeenLastCalledWith(40 / 128);
    expect(await rec.stop()).toBe("open items");
    expect(track.stop).toHaveBeenCalled();
    expect(close).toHaveBeenCalled();
    expect(sent()).toHaveLength(1);
    expect(sent()[0][1]).toEqual(new Uint8Array([1, 2, 3]));
    expect(sent()[0][2]).toEqual({ headers: { "x-voice-id": expect.any(String), "x-voice-locale": "en" } });
  });

  it("sends nothing when nothing was heard", async () => {
    loud = 1;
    const { rec } = await recording();
    expect(await rec.stop()).toBe("");
    expect(invoke).not.toHaveBeenCalled();
    expect(track.stop).toHaveBeenCalled();
  });

  it("sends the same audio when stopped again after a failure", async () => {
    vi.mocked(invoke).mockRejectedValueOnce("transport.failed").mockResolvedValue("second");
    const { rec } = await recording();
    await expect(rec.stop()).rejects.toBe("transport.failed");
    expect(await rec.stop()).toBe("second");
    expect(sent()).toHaveLength(2);
    expect(sent()[1][1]).toBe(sent()[0][1]);
  });

  it("asks once when stopped twice", async () => {
    vi.mocked(invoke).mockResolvedValue("once");
    const { rec } = await recording();
    expect(await Promise.all([rec.stop(), rec.stop()])).toEqual(["once", "once"]);
    expect(sent()).toHaveLength(1);
  });

  it("closes the microphone on a cancel and sends nothing", async () => {
    const { rec } = await recording();
    await rec.cancel();
    expect(track.stop).toHaveBeenCalled();
    expect(close).toHaveBeenCalled();
    expect(invoke).not.toHaveBeenCalled();
    expect(await rec.stop()).toBe("");
  });

  it("tells the Rust side of a cancel while the words are awaited", async () => {
    let answer: (words: string) => void = () => {};
    vi.mocked(invoke).mockImplementation((command) => (command === "voice_words" ? new Promise<string>((done) => (answer = done)) : Promise.resolve()));
    const { rec } = await recording();
    const words = rec.stop();
    await vi.waitFor(() => expect(sent()).toHaveLength(1));
    await rec.cancel();
    const { "x-voice-id": id } = (sent()[0][2] as { headers: Record<string, string> }).headers;
    expect(invoke).toHaveBeenLastCalledWith("voice_cancel", { id });
    answer("late");
    await words;
  });

  it("keeps the name of a refusal", async () => {
    getUserMedia.mockRejectedValueOnce(Object.assign(new Error("no"), { name: "NotAllowedError" }));
    await expect(voice.start({ level: () => {}, ended: () => {} })).rejects.toMatchObject({ name: "NotAllowedError" });
  });
});
