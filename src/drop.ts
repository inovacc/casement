// Files dropped on Lumi's panel (docs/BUGS.md B-drop-does-nothing): a recording starts `/kb video` for it, minutes or a transcript
// start `/kb add file`, an image stands beside the question, anything else is answered with the kinds that can be kept. The Lumi
// webview keeps Tauri's drop handler, which gives each dropped file's path (`@tauri-apps/api/webview`, `onDragDropEvent`); the pages and the main window turn it off so
// their own HTML drag and drop works (`tabs.rs`, `tauri.conf.json`). The commands are the ones the person can type; nothing new
// decides here which file is which beyond its extension, which is what the commands check too (`video_kb.rs` `media_type`,
// `kb_files.rs` `format_of`).
import { invoke } from "@tauri-apps/api/core";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import type { NoteEvent } from "lumi";
import { inWords } from "./errors";

const RECORDING = ["mp4", "mkv", "webm", "mov", "m4a", "mp3", "wav"];
const DOCUMENT = ["txt", "md", "docx", "vtt", "srt"];
const IMAGE = new Map([["png", "image/png"], ["jpg", "image/jpeg"], ["jpeg", "image/jpeg"]]);

const nameOf = (path: string) => path.split(/[\\/]/).pop() ?? path;

/** The extension of a dropped path in small letters, or nothing. */
function extension(path: string): string {
  const name = nameOf(path);
  const dot = name.lastIndexOf(".");
  return dot > 0 ? name.slice(dot + 1).toLowerCase() : "";
}

/** The `/kb` arguments for one dropped path, or `null` for a kind neither command keeps. */
export function kbArgs(path: string): { command: "kb_run" | "kb_knowledge"; args: string } | null {
  // The commands read a quoted path up to the next double quote; Windows names cannot hold one, so such a path is not sent.
  if (path.includes('"')) return null;
  const ext = extension(path);
  if (RECORDING.includes(ext)) return { command: "kb_run", args: `video "${path}"` };
  if (DOCUMENT.includes(ext)) return { command: "kb_knowledge", args: `add file "${path}"` };
  return null;
}

/**
 * Listens for files dropped on the panel; the returned function stops listening. An image goes to `hand`, which gives it to the panel as
 * one picked with its button (`onHanded`); every other file is answered in a note.
 */
export function dropNotes(listener: (event: NoteEvent) => void, hand: (image: File) => void): () => void {
  let off: (() => void) | undefined;
  let closed = false;
  let n = 0;
  const say = (text: string, mark = "a file you dropped on the panel; Casement ran the /kb command for it") => {
    n += 1;
    listener({ kind: "show", note: { id: `drop-${n}`, text, mark } });
  };
  void getCurrentWebview()
    .onDragDropEvent(async (event) => {
      if (event.payload.type !== "drop") return;
      for (const path of event.payload.paths) {
        const name = nameOf(path);
        const type = IMAGE.get(extension(path));
        if (type) {
          try {
            hand(new File([await invoke<ArrayBuffer>("image_dropped", { path })], name, { type }));
          } catch (error) {
            say(`${name}: ${inWords(error)}`, "an image you dropped on the panel; nothing was sent");
          }
          continue;
        }
        const run = kbArgs(path);
        if (!run) {
          say(`${name}: only recordings (.mp4 .mkv .webm .mov .m4a .mp3 .wav) and minutes or transcripts (.txt .md .docx .vtt .srt) can be kept, and only a PNG or a JPEG goes with a question.`);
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
