// The host command of the measurement (PROPOSED, spec/26 section 27, H-168): `/measure`. The Rust side (`src-tauri/src/measure.rs`)
// stores the measurements; this file asks and writes the figures as plain text lines.
import { invoke } from "@tauri-apps/api/core";
import { identityLines, runNumbersLine } from "./shell";
import { inWords } from "./errors";

type Stat = { n: number; p50: number; p95: number; min: number; max: number };
type Summary = { total: number; phases: Record<string, Stat>; outcomes: Record<string, Record<string, number>> };
type MeasureSummary = { since_unix_ms: number; summary: Summary; failing: string | null };

/** `/measure`: what the last seven days hold, per kind and phase, and whether the writing of measurements is failing. */
export async function measureCommand(): Promise<string> {
  try {
    const m = await invoke<MeasureSummary>("measure_summary");
    const lines = [`Measurements of the last 7 days: ${m.summary.total}. They cannot be turned off and are discarded after seven days.`];
    if (m.failing) lines.push(`The measurement is FAILING: ${m.failing}`);
    for (const [key, stat] of Object.entries(m.summary.phases)) lines.push(`${key}: p50 ${stat.p50} ms, p95 ${stat.p95} ms, min ${stat.min}, max ${stat.max} (n ${stat.n})`);
    for (const [kind, counts] of Object.entries(m.summary.outcomes)) lines.push(`${kind}: ${Object.entries(counts).map(([k, n]) => `${k} ${n}`).join(", ")}`);
    // This run's own numbers (`src-tauri/src/shell.rs`): not part of the stored measurements.
    lines.push(await runNumbersLine());
    // Which build this is and where its data is (`src-tauri/src/identity.rs`).
    lines.push(...(await identityLines()));
    return lines.join("\n");
  } catch (error) {
    return `The measurement could not be read: ${inWords(error)}`;
  }
}
