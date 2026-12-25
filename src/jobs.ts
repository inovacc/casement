// What Casement ran by itself (`src-tauri/src/app_state.rs`, `note_ran_unattended`): a job the application started with nobody typing a
// command, such as reading Instagram's saved list at start. The shell keeps each result in the database and tells the panel with the
// event `job-ended`. A result the panel was not there to show (it was closed, or the application had not started it yet) is asked once
// when the panel starts (`jobs_untold`) and shown then; what the panel showed is marked told (`jobs_told`) so it is not shown again.
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type { NoteEvent } from "lumi";
import { hostTexts } from "./host-texts";

/** One run of an application's command, as the shell holds it (`app_state::Run`). */
export type Run = { seq: number; application: string; command: string; origin: string; started_at: string; ended_at: string; result: string; told_at: string | null };

/** The shell's event when a job the application ran by itself ends (`app_state::JOB_ENDED`). */
const JOB_ENDED = "job-ended";
/** What a stored time looks like (RFC 3339). Text of another shape is never read as a date, so a word with a digit in it is not one either. */
const STAMP = /^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}/;

/** The stored time as a date; `null` when the text is not a time. */
function moment(stamp: string): Date | null {
  if (!STAMP.test(stamp)) return null;
  const at = new Date(stamp);
  return Number.isNaN(at.getTime()) ? null : at;
}

/** A stored time as the browser shows a date and its hour and minute; text that is not a time is shown as it was stored. */
function whole(stamp: string): string {
  const at = moment(stamp);
  return at === null ? stamp : at.toLocaleString(undefined, { year: "numeric", month: "2-digit", day: "2-digit", hour: "2-digit", minute: "2-digit" });
}

/** A stored time as the browser shows its hour and minute; text that is not a time is shown as it was stored. */
function hours(stamp: string): string {
  const at = moment(stamp);
  return at === null ? stamp : at.toLocaleTimeString(undefined, { hour: "2-digit", minute: "2-digit" });
}

/** The mail agent's note, under its own name: how many messages it found and each one's sender, subject and hour, or why it could not look. */
function mailNote(run: Run): { id: string; text: string; mark: string } {
  const words = hostTexts().mailAgent;
  const [first, ...rest] = run.result.split("\n");
  const count = /^(\d+) new$/.exec(first);
  const head = count ? words.found(Number(count[1]), hours(run.ended_at)) : words.stopped(hours(run.ended_at));
  const why = first.replace(/^stopped, since -?\d+: /, "");
  return { id: `job-${run.seq}`, text: [head, "", ...(count ? [] : [why]), ...rest].join("\n"), mark: words.mark };
}

/** The note for a job the application ran by itself: what ran and when, then its result as it was. */
export function jobNote(run: Run): { id: string; text: string; mark: string } {
  if (run.application === "gmail" && run.command === "new-mail") return mailNote(run);
  const application = run.application.charAt(0).toLocaleUpperCase() + run.application.slice(1);
  const head = `${application} ran ${run.command} by itself, ${whole(run.started_at)} to ${hours(run.ended_at)}.`;
  return {
    id: `job-${run.seq}`,
    text: `${head}\n\n${run.result}`,
    mark: "a job Casement ran by itself; nobody asked for it at that moment. Kept in the applications' state (/app state)",
  };
}

/**
 * The panel's notes for the jobs the application ran by itself, for `onNote`: what ended while the panel was away, asked once at start,
 * and each job that ends after that, as it arrives. A note is marked told once it was handed to the panel. The returned function stops
 * listening, also when called before `listen` resolved.
 */
export function jobNotes(listener: (event: NoteEvent) => void): () => void {
  let off: (() => void) | undefined;
  let closed = false;
  const show = async (runs: Run[]) => {
    if (closed || runs.length === 0) return;
    for (const run of runs) listener({ kind: "show", note: jobNote(run) });
    await invoke("jobs_told", { seqs: runs.map((run) => run.seq) }).catch(() => undefined);
  };
  void listen<Run>(JOB_ENDED, (ev) => void show([ev.payload]))
    .then((unlisten) => {
      if (closed) unlisten();
      else off = unlisten;
    })
    // The past is asked after the listening began, so a job that ends between the two is in the one or the other. A note shown twice has the same id.
    .then(() => (closed ? [] : invoke<Run[]>("jobs_untold")))
    .then(show)
    .catch(() => undefined);
  return () => {
    closed = true;
    off?.();
  };
}
