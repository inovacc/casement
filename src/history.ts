// The host command of the audit history: `/history [YYYY-MM-DD]`. The Rust side (`src-tauri/src/history.rs`) keeps every step Lumi makes
// in a file of its own; this file asks for one local day and writes it as plain text lines. Reading the history runs no turn and records no step.
import { invoke } from "@tauri-apps/api/core";
import { inWords } from "./errors";

type Step = {
  at: string;
  ended_at: string | null;
  label: string;
  status: string;
  code: string | null;
  bytes: number | null;
  interrupted: boolean;
  actor: { kind: string; id: string; name: string };
  counts: { found?: number; read?: number; script?: Script; removed?: Removed } | null;
};
/** What a step's read took out of the outside text before anyone read it: a count per kind, never the text (the Lumi specification, R-02.93). */
type Removed = { hidden_text?: number; invisible_characters?: number };

/**
 * The fixed words of a removal beside its step (R-02.94): the tool's label, the kind and the count. The same sentences `/tools call`
 * prints (`notices` in `src-tauri/src/tools.rs`).
 */
export function removedLines(label: string, removed: Removed): string[] {
  const lines: string[] = [];
  if ((removed.hidden_text ?? 0) > 0) lines.push(`${label}: hidden text was left out (${removed.hidden_text}). What was read is not the whole text.`);
  if ((removed.invisible_characters ?? 0) > 0) lines.push(`${label}: invisible characters were removed (${removed.invisible_characters}).`);
  return lines.map((text) => `      ${text}`);
}
/** Which page script ran in a step and what it counted (`src-tauri/src/pack_host.rs`): facts and numbers, nothing of the page. */
type Script = { pack: string; version: string; hash: string; name: string; seen?: number; rows?: number; dropped?: number; hidden?: number; bytes?: number; probe?: Probe };
/** Why a script saw no link (SP-B R-17a): counts, path shapes and attribute names the shell checked. Never a text of the page. */
type Probe = { counts: Record<string, number>; shapes: string[]; current: string[]; others: string[]; attrs: string[] };

const PROBE_COUNTS: [string, string][] = [
  ["walked", "walked"],
  ["visited", "visited"],
  ["anchors", "anchors"],
  ["jobs", "under /jobs"],
  ["current", "with currentJobId"],
  ["posting", "posting links, rendered or not"],
  ["jobid", "elements with a job-id attribute"],
  ["iframes", "iframes"],
  ["shadows", "shadow roots"],
  ["buttons", "buttons"],
];

/** The probe of a step as lines of its own, each indented under the step. */
export function probeLines(probe: Probe): string[] {
  const lines = [`probe: ${PROBE_COUNTS.map(([name, said]) => `${said} ${probe.counts[name] ?? "?"}`).join(", ")}`];
  const list = (said: string, items: string[]) => {
    if (items.length) lines.push(`probe ${said}: ${items.join("  ")}`);
  };
  list("paths under /jobs", probe.shapes);
  list("paths under /jobs with currentJobId", probe.current);
  list("other paths", probe.others);
  list("attribute names with job", probe.attrs);
  return lines.map((text) => `      ${text}`);
}

/** The script of a step as text: `script linkedin-jobs 0.1.0 listing 3f9a61c0b2d4: seen 3, rows 1, dropped 0, hidden 2, 214 B`. */
export function scriptText(script: Script): string {
  const counted = (["seen", "rows", "dropped", "hidden"] as const).filter((name) => typeof script[name] === "number").map((name) => `${name} ${script[name]}`);
  if (typeof script.bytes === "number") counted.push(`${script.bytes} B`);
  const head = `script ${script.pack} ${script.version} ${script.name} ${script.hash}`;
  return counted.length === 0 ? head : `${head}: ${counted.join(", ")}`;
}
type Episode = { id: string; kind: string; state: string; started_at: string; ended_at: string | null; outcome: string | null; code: string | null; steps: Step[] };
type Listing = { day: string; days: string[]; episodes: Episode[] };

/** A stored UTC time as the local time of day, with milliseconds. */
function clock(stamp: string): string {
  const d = new Date(stamp);
  const two = (n: number) => String(n).padStart(2, "0");
  return `${two(d.getHours())}:${two(d.getMinutes())}:${two(d.getSeconds())}.${String(d.getMilliseconds()).padStart(3, "0")}`;
}

function stepLine(step: Step): string {
  const parts = [`${clock(step.at)} → ${step.ended_at ? clock(step.ended_at) : "…"}`, step.actor.name, step.label];
  if (step.interrupted) parts.push("(interrupted, no end)");
  else parts.push(step.code ? `${step.status} (${step.code})` : step.status);
  if (step.bytes !== null) parts.push(`${step.bytes} B`);
  if (step.counts && (step.counts.found !== undefined || step.counts.read !== undefined)) parts.push(`found ${step.counts.found ?? 0}, read ${step.counts.read ?? 0}`);
  if (step.counts?.script) parts.push(scriptText(step.counts.script));
  const probe = step.counts?.script?.probe;
  const removed = step.counts?.removed;
  return [`  ${parts.join("  ")}`, ...(removed ? removedLines(step.label, removed) : []), ...(probe ? probeLines(probe) : [])].join("\n");
}

function episodeLines(episode: Episode): string[] {
  const end = episode.state === "interrupted" ? "(interrupted, no end)" : episode.ended_at ? clock(episode.ended_at) : "running";
  const outcome = episode.outcome ? `  ${episode.code ? `${episode.outcome} (${episode.code})` : episode.outcome}` : "";
  const head = `${clock(episode.started_at)} → ${end}  ${episode.kind} ${episode.id}${outcome}`;
  return [head, ...(episode.steps.length ? episode.steps.map(stepLine) : ["  (no step)"])];
}

/** `/history [YYYY-MM-DD]`: one block per episode of that local day, newest first, one line per step. */
export async function historyCommand(args: string): Promise<string> {
  try {
    const day = args.trim();
    const listing = await invoke<Listing>("history_list", { day: day === "" ? null : day });
    const lines = [`History of ${listing.day}: ${listing.episodes.length} episode(s).`];
    for (const episode of listing.episodes) lines.push("", ...episodeLines(episode));
    const others = listing.days.filter((d) => d !== listing.day);
    if (others.length) lines.push("", `Other days kept: ${others.join(", ")}`);
    return lines.join("\n");
  } catch (error) {
    return `The history could not be read: ${inWords(error)}`;
  }
}
