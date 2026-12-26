// What Lumi is doing while a host command runs (operator, 2026-11-25: "no da para saber si él está trabajando o nada").
// Every host command is wrapped: from its start to its answer the panel shows a note "Working on /name · m:ss", ticking
// each second, with the step the Rust side last told (`command-step` events, `src-tauri/src/progress.rs`). The note goes
// when the answer comes. The note is the panel's own (`onNote`, spec/26 section 22.5): marked as not from the AI, never sent.
import { listen } from "@tauri-apps/api/event";
import type { HostCommand, NoteEvent } from "lumi";

type Listener = (event: NoteEvent) => void;
const listeners = new Set<Listener>();
const steps = new Map<string, string>();
let stepsOn = false;

/** The panel's note listener, kept so a running command can show its note. */
export function workingNotes(listener: Listener): () => void {
  listeners.add(listener);
  if (!stepsOn) {
    stepsOn = true;
    void listen<{ command: string; text: string }>("command-step", (ev) => steps.set(ev.payload.command, ev.payload.text));
  }
  return () => listeners.delete(listener);
}

function emit(event: NoteEvent) {
  for (const l of listeners) l(event);
}

/** `m:ss` of a duration in milliseconds. */
export function elapsed(ms: number): string {
  const s = Math.floor(ms / 1000);
  return `${Math.floor(s / 60)}:${String(s % 60).padStart(2, "0")}`;
}

/** The note's text for command `name` running `ms`, with its last step. */
export function workingText(name: string, ms: number, step?: string): string {
  return `Working on /${name} · ${elapsed(ms)}${step ? `\n${step}` : ""}`;
}

let runs = 0;
let quiet = false;

/** Starts `work` with no working note: a command it calls before its first `await` runs unseen (a program's page work, `agent.ts`). */
export function unseen<T>(work: () => Promise<T>): Promise<T> {
  quiet = true;
  try {
    return work();
  } finally {
    quiet = false;
  }
}

/** `command` with its run shown as working while it runs. */
export function withWorking(command: HostCommand): HostCommand {
  const run = command.run;
  return {
    ...command,
    run: async (args: string) => {
      if (quiet) return await run(args);
      const id = `working-${command.name}-${++runs}`;
      const start = Date.now();
      steps.delete(command.name);
      const show = () =>
        emit({ kind: "show", note: { id, text: workingText(command.name, Date.now() - start, steps.get(command.name)), mark: "Casement is working on it; the answer comes when it ends" } });
      show();
      const tick = setInterval(show, 1000);
      try {
        return await run(args);
      } finally {
        clearInterval(tick);
        steps.delete(command.name);
        emit({ kind: "remove", id });
      }
    },
  };
}