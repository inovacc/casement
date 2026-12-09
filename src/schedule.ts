// `/schedule` (`src-tauri/src/schedule.rs`): the panel's side. The words are parsed here into the verb and fields the Rust command
// takes; the Rust side checks them again and holds the list of commands that may run unattended.

export const SCHEDULE_USAGE =
  "/schedule [list] | /schedule every <minutes> @<app> <command> | /schedule at-start @<app> <command> | /schedule off <id> | /schedule on <id> | /schedule remove <id>";

export const MIN_EVERY = 5;
export const MAX_EVERY = 10080;

export type ScheduleRequest =
  | { verb: "list" }
  | { verb: "every"; minutes: number; application: string; command: string }
  | { verb: "at-start"; application: string; command: string }
  | { verb: "on" | "off" | "remove"; id: number };

/** `@<app> <command words>`: the application without its at sign, lower-cased, and the command as one line of single-spaced words. */
function target(text: string): { application: string; command: string } | null {
  const m = /^@(\S+)\s+(\S.*)$/s.exec(text.trim());
  if (!m) return null;
  return { application: m[1].toLowerCase(), command: m[2].trim().replace(/\s+/g, " ").toLowerCase() };
}

/** A whole number written in digits only; anything else (a sign, a fraction, an exponent, words) is not one. */
function whole(text: string): number | null {
  if (!/^\d{1,15}$/.test(text)) return null;
  return Number(text);
}

/** The request the typed words make, or the sentence that says what is wrong. */
export function parseSchedule(args: string): ScheduleRequest | string {
  const text = args.trim();
  if (text === "" || /^list$/i.test(text)) return { verb: "list" };
  const m = /^(\S+)\s*(.*)$/s.exec(text);
  if (!m) return `Use ${SCHEDULE_USAGE}`;
  const verb = m[1].toLowerCase();
  const rest = m[2].trim();
  if (verb === "every") {
    const n = /^(\S+)\s+(.*)$/s.exec(rest);
    const minutes = n ? whole(n[1]) : null;
    if (!n || minutes === null) return `Use ${SCHEDULE_USAGE}`;
    if (minutes < MIN_EVERY || minutes > MAX_EVERY) return `Minutes must be from ${MIN_EVERY} to ${MAX_EVERY} (a week); ${n[1]} is not.`;
    const job = target(n[2]);
    if (!job) return `Use ${SCHEDULE_USAGE}`;
    return { verb: "every", minutes, ...job };
  }
  if (verb === "at-start" || verb === "atstart") {
    const job = target(rest);
    if (!job) return `Use ${SCHEDULE_USAGE}`;
    return { verb: "at-start", ...job };
  }
  if (verb === "on" || verb === "off" || verb === "remove") {
    const id = whole(rest);
    if (id === null) return `Use ${SCHEDULE_USAGE}`;
    return { verb, id };
  }
  return `Use ${SCHEDULE_USAGE}`;
}
