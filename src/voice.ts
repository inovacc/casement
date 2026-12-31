// Speaking a message (`src-tauri/src/voice.rs`): the panel records here, the recording goes to the Rust side when the person
// stops, and the words come back for the message box. The panel holds the 60 s limit, the short tap and the drawing. The audio
// lives in this window's memory until its words are here and is stored nowhere (R-03.21).

import { invoke } from "@tauri-apps/api/core";
import type { HostVoice } from "lumi";
import { hostLocale } from "./host-texts";

/** The loudness (0 to 1) a recording must rise above at least once to be sent: under it the microphone gave only its own noise. */
const QUIET = 0.02;
/** How often the level is read, in milliseconds. */
const LEVEL_MS = 50;

export const voice: HostVoice = {
  async start(on) {
    // A refusal keeps its name (`NotAllowedError`), which the panel reads.
    const stream = await navigator.mediaDevices.getUserMedia({ audio: true });
    let context: AudioContext | undefined;
    let timer: ReturnType<typeof setInterval> | undefined;
    let open = true;
    const close = () => {
      if (!open) return;
      open = false;
      clearInterval(timer);
      stream.getTracks().forEach((track) => track.stop());
      context?.close().catch(() => undefined);
    };

    const chunks: Blob[] = [];
    // The audio is let go: delivered, silent or cancelled.
    let over = false;
    let recorder: MediaRecorder;
    let stopped: Promise<void>;
    let loudest = 0;
    // A context that never ran read nothing, so its silence says nothing: the recording is then sent.
    let measured = false;
    try {
      context = new AudioContext();
      void context.resume().catch(() => undefined);
      const analyser = context.createAnalyser();
      context.createMediaStreamSource(stream).connect(analyser);
      const samples = new Uint8Array(analyser.fftSize);
      recorder = new MediaRecorder(stream, { mimeType: "audio/webm;codecs=opus" });
      // The recorder hands its data over after `stop()`: a cancelled recording keeps none of it.
      recorder.ondataavailable = (e) => void (over || chunks.push(e.data));
      stopped = new Promise((done) => (recorder.onstop = () => done()));
      recorder.start();
      timer = setInterval(() => {
        analyser.getByteTimeDomainData(samples);
        // The bytes stand around 128; the farthest one is the loudness now.
        const level = samples.reduce((most, s) => Math.max(most, Math.abs(s - 128)), 0) / 128;
        measured ||= context?.state === "running";
        loudest = Math.max(loudest, level);
        on.level(level);
      }, LEVEL_MS);
    } catch (e) {
      close();
      throw e;
    }
    // A microphone taken away ends its track; `stop()` here does not.
    stream.getTracks().forEach((track) => track.addEventListener("ended", () => on.ended()));

    const id = crypto.randomUUID();
    let audio: Uint8Array | undefined;
    let awaiting: Promise<string> | undefined;
    // The recording is with the Rust side: a cancel must reach it there.
    let sending = false;
    const end = () => {
      if (recorder.state !== "inactive") recorder.stop();
      close();
    };
    const drop = () => {
      over = true;
      audio = undefined;
      chunks.length = 0;
    };

    const words = async () => {
      end();
      if (!over && !audio) {
        await stopped;
        const bytes = new Uint8Array(await new Blob(chunks).arrayBuffer());
        // A cancel may have come meanwhile.
        if (!over) audio = bytes;
        chunks.length = 0;
      }
      if (!audio || (measured && loudest <= QUIET)) {
        drop();
        return "";
      }
      sending = true;
      try {
        const said = await invoke<string>("voice_words", audio, { headers: { "x-voice-id": id, "x-voice-locale": hostLocale() } });
        drop();
        return said;
      } finally {
        sending = false;
      }
    };

    return {
      // Asked again while its words are awaited: the same words, not a second request.
      stop: () => (awaiting ??= words().finally(() => (awaiting = undefined))),
      async cancel() {
        end();
        drop();
        if (sending) await invoke("voice_cancel", { id });
      },
    };
  },
};
