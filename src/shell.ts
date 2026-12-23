// The shell's own commands and note (`src-tauri/src/shell.rs`): `/startup`, this run's numbers for `/measure`, and the note the panel
// shows the first time the window was hidden to the tray. Nothing here runs a turn or records a step.
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type { NoteEvent } from "lumi";
import { inWords } from "./errors";

const TRAY_NOTICE_EVENT = "shell-tray-notice";
const TRAY_NOTE = "shell-tray";
const BYTES_PER_MIB = 1024 * 1024;

type RunNumbers = { window_ms: number | null; shell_private_bytes: number | null; hidden: boolean };

/** `/startup [on|off|status]`: the answer is the Rust side's sentence. */
export async function startupCommand(args: string): Promise<string> {
  try {
    return await invoke<string>("startup_run", { args });
  } catch (error) {
    return `The start with Windows could not be read or changed: ${inWords(error)}`;
  }
}

type Identity = { identifier: string; kind: string; data: string | null; local: string | null };

/** Lines for `/measure`: the identifier this build runs under, its kind and its two data folders (`src-tauri/src/identity.rs`). */
export async function identityLines(): Promise<string[]> {
  try {
    const i = await invoke<Identity>("identity_status");
    return [`identifier ${i.identifier}`, `kind ${i.kind}`, `data folder ${i.data ?? "not named by the system"}`, `local data folder ${i.local ?? "not named by the system"}`];
  } catch (error) {
    return [`This build's identifier could not be read: ${inWords(error)}`];
  }
}

/** One line for `/measure`: this run's time to a window and the shell's memory now. Kept in memory only, never stored. */
export async function runNumbersLine(): Promise<string> {
  try {
    const n = await invoke<RunNumbers>("shell_numbers");
    const windowPart = n.window_ms === null ? (n.hidden ? "started with no window" : "window not shown yet") : `window shown ${n.window_ms} ms after the start`;
    const memory = n.shell_private_bytes === null ? "memory not read" : `the shell holds ${(n.shell_private_bytes / BYTES_PER_MIB).toFixed(1)} MiB private (its web views are other processes)`;
    return `This run: ${windowPart}; ${memory}.`;
  } catch (error) {
    return `This run's numbers could not be read: ${inWords(error)}`;
  }
}

/** The note of the first time the window was closed to the tray: the panel keeps it until the person reads it on coming back. */
export function shellNotes(listener: (event: NoteEvent) => void): () => void {
  let closed = false;
  let off: (() => void) | undefined;
  void listen(TRAY_NOTICE_EVENT, () => {
    listener({
      kind: "show",
      note: {
        id: TRAY_NOTE,
        text: "Closing the window did not quit Casement: it kept running, with its icon in the tray, and so did what it supervises. To quit: the tray icon's menu, Quit. To make closing quit instead: close_hides = false under [shell] in casement.toml.",
        mark: "the app; nothing was sent",
      },
    });
  }).then((unlisten) => {
    if (closed) unlisten();
    else off = unlisten;
  });
  return () => {
    closed = true;
    off?.();
  };
}
