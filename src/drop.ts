// Files dropped on Lumi's panel (docs/BUGS.md B-drop-does-nothing): a recording starts `/kb video` for it, minutes or a transcript
// start `/kb add file`, anything else is answered with the kinds that can be kept. The Lumi webview keeps Tauri's drop handler,
// which gives each dropped file's path (`@tauri-apps/api/webview`, `onDragDropEvent`); the pages and the main window turn it off so
// their own HTML drag and drop works (`tabs.rs`, `tauri.conf.json`). The commands are the ones the person can type; nothing new
// decides here which file is which beyond its extension, which is what the commands check too (`video_kb.rs` `media_type`,
// `kb_files.rs` `format_of`).
import { invoke } from "@tauri-apps/api/core";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import type { NoteEvent } from "lumi";
import { inWords } from "./errors";

const RECORDING = ["mp4", "mkv", "webm", "mov", "m4a", "mp3", "wav"];
const DOCUMENT = ["txt", "md", "docx", "vtt", "srt"];

/** The `/kb` arguments for one dropped path, or `null` for a kind neither command keeps. */
export function kbArgs(path: string): { command: "kb_run" | "kb_knowledge"; args: string } | null {
  // The commands read a quoted path up to the next double quote; Windows names cannot hold one, so such a path is not sent.
  if (path.includes('"')) return null;
  const name = path.split(/[\\/]/).pop() ?? path;
  const dot = name.lastIndexOf(".");
  const ext = dot > 0 ? name.slice(dot + 1).toLowerCase() : "";
  if (RECORDING.includes(ext)) return { command: "kb_run", args: `video "${path}"` };
  if (DOCUMENT.includes(ext)) return { command: "kb_knowledge", args: `add file "${path}"` };
  return null;
}

/** Listens for files dropped on the panel and answers each one in a note; the returned function stops listening. */
export function dropNotes(listener: (event: NoteEvent) => void): () => void {
  let off: (() => void) | undefined;
  let closed = false;
  let n = 0;
  const say = (text: string) => {
    n += 1;
    listener({ kind: "show", note: { id: `drop-${n}`, text, mark: "a file you dropped on the panel; Casement ran the /kb command for it" } });
  };
  void getCurrentWebview()
    .onDragDropEvent(async (event) => {
      if (event.payload.type !== "drop") return;
      for (const path of event.payload.paths) {
        const name = path.split(/[\\/]/).pop() ?? path;
        const run = kbArgs(path);
        if (!run) {
          say(`${name}: only recordings (.mp4 .mkv .webm .mov .m4a .mp3 .wav) and minutes or transcripts (.txt .md .docx .vtt .srt) can be kept. An image goes with a question through the image button beside it.`);
          continue;
        }
        try {
          say(await invoke<string>(run.command, { args: run.args }));
        } catch (error) {
          say(`${name}: ${inWords(error)}`);
        }
      }
    })
    .then((unlisten) => {
      if (closed) unlisten();
      else off = unlisten;
    });
  return () => {
    closed = true;
    off?.();
  };
}
