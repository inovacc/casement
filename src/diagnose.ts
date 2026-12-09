// `/diagnose` (`src-tauri/src/diagnose.rs`): the panel's side. Only `act` lives here, because the command it runs is a Lumi command
// and Lumi's commands live in this panel: the Rust side begins a recording (`diagnose_begin`), the panel runs the command, and the
// Rust side ends the recording after its window of seconds and answers the summary (`diagnose_end`). Every other verb is one call.

export const DIAGNOSE_ACT_USAGE = "/diagnose act [@<app>[:<account>]] [seconds] /<command> [words]";

export type Act = { target: string | null; seconds: string | null; command: string };

/** The words after `act`: an optional `@target`, an optional whole number of seconds, then the command with its slash. */
export function parseAct(rest: string): Act | string {
  let text = rest.trim();
  let target: string | null = null;
  let seconds: string | null = null;
  const at = /^@(\S+)\s*/.exec(text);
  if (at) {
    target = at[1];
    text = text.slice(at[0].length);
  }
  const secs = /^(\d+)\s+/.exec(text);
  if (secs) {
    seconds = secs[1];
    text = text.slice(secs[0].length);
  }
  if (!text.startsWith("/") || text.length < 2) return DIAGNOSE_ACT_USAGE;
  return { target, seconds, command: text };
}

/** The command's name and its arguments: `/jira rovo open newtab` is `["jira", "rovo open newtab"]`. */
export function splitCommand(line: string): [string, string] {
  const body = line.replace(/^\//, "").trim();
  const space = body.search(/\s/);
  return space < 0 ? [body.toLowerCase(), ""] : [body.slice(0, space).toLowerCase(), body.slice(space).trim()];
}
