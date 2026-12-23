// The host commands of the runtimes: `/runtimes`, `/runtimes start <domain>`, `/runtimes stop <domain>` and the development command `/runtimes stress <domain> <MiB>`, and the
// notes the panel shows when a domain is in quarantine or the configuration file had something wrong in it.
// The Rust side (`src-tauri/src/supervisor/mod.rs`) starts one process per domain when an application of it opens, starts it again after a
// failure and puts it in quarantine after too many. Nothing here runs a turn or records a step.
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type { NoteEvent } from "lumi";
import { inWords } from "./errors";

type Runtime = {
  domain: string;
  state: string;
  pid: number | null;
  private_bytes: number | null;
  cpu_ms: number | null;
  restarts: number;
  last_failure: string | null;
  last_failure_at: string | null;
  failures: number;
  backoff_ms: number | null;
  idle_ms: number | null;
  last_stop: string | null;
  holders: number;
  /** The kinds of what holds the domain now: `tab`, `tool call`. */
  holder_kinds: string[];
  memory_limit_bytes: number;
  peak_job_bytes: number | null;
};

const BYTES_PER_MIB = 1024 * 1024;
const MS_PER_SECOND = 1000;
const USAGE = "Usage: /runtimes [start <domain> | stop <domain> | stress <domain> <MiB>]";
const STOPPED = "stopped";
/** The id of the one note about the configuration file. */
const CONFIGURATION_NOTE = "runtime-configuration";
/** The event of the Rust side when a domain enters or leaves quarantine (`supervisor::QUARANTINE_EVENT`). */
const QUARANTINE_EVENT = "runtime-quarantine";
const QUARANTINED = "quarantined";

function failure(runtime: Runtime): string {
  return runtime.last_failure_at === null ? `${runtime.last_failure}` : `${runtime.last_failure} (${runtime.last_failure_at})`;
}

/** The state, with what is left of a wait before a restart, of the idle time of a runtime nothing holds, or why it was asked to stop. */
function state(runtime: Runtime): string {
  if (runtime.backoff_ms !== null) return `${runtime.state} ${(runtime.backoff_ms / MS_PER_SECOND).toFixed(1)} s left`;
  if (runtime.idle_ms !== null) return `${runtime.state}, idle, stops in ${Math.ceil(runtime.idle_ms / MS_PER_SECOND)} s`;
  if (runtime.state === STOPPED && runtime.last_stop !== null) return `${runtime.state} (${runtime.last_stop})`;
  return runtime.state;
}

function line(runtime: Runtime): string {
  const parts = [runtime.domain, state(runtime)];
  parts.push(runtime.pid === null ? "no process" : `process ${runtime.pid}`);
  if (runtime.private_bytes !== null) parts.push(`${(runtime.private_bytes / BYTES_PER_MIB).toFixed(1)} MiB private`);
  if (runtime.cpu_ms !== null) parts.push(`${runtime.cpu_ms} ms of processor`);
  parts.push(`limit ${(runtime.memory_limit_bytes / BYTES_PER_MIB).toFixed(0)} MiB`);
  if (runtime.peak_job_bytes !== null) parts.push(`peak ${(runtime.peak_job_bytes / BYTES_PER_MIB).toFixed(1)} MiB`);
  parts.push(runtime.holders === 0 ? "holders 0" : `holders ${runtime.holders} (${runtime.holder_kinds.join(", ")})`);
  parts.push(`restarts ${runtime.restarts}`);
  if (runtime.failures > 0) parts.push(`recent failures ${runtime.failures}`);
  if (runtime.last_failure !== null) parts.push(`last failure: ${failure(runtime)}`);
  return `  ${parts.join("  ")}`;
}

async function list(): Promise<string> {
  const runtimes = await invoke<Runtime[]>("runtimes_list");
  if (runtimes.length === 0) return "No domain has a runtime.";
  return [`Runtimes: ${runtimes.length} domain(s).`, ...runtimes.map(line)].join("\n");
}

/**
 * `/runtimes`: one line per domain: state (with what is left of a wait before a restart, of the idle time of a runtime nothing holds, or why
 * it was asked to stop: idle, quit, by hand), process id, private memory, processor time, memory limit, peak memory of the run, holders,
 * restarts, recent failures, last failure and when. `/runtimes start <domain>`: starts a domain by hand, which ends its quarantine.
 * `/runtimes stop <domain>`: asks its runtime to drain now; it starts again when an application of the domain opens or by hand. `/runtimes stress <domain> <MiB>`: a development command (a debug build only) that asks the domain's runtime to take
 * that much memory, so its limit can be seen to act.
 */
export async function runtimesCommand(args: string): Promise<string> {
  const words = args.split(/\s+/).filter((word) => word !== "");
  try {
    if (words.length === 0) return await list();
    if (words.length === 2 && words[0] === "start") return await invoke<string>("runtimes_start", { domain: words[1] });
    if (words.length === 2 && words[0] === "stop") return await invoke<string>("runtimes_stop", { domain: words[1] });
    if (words.length === 3 && words[0] === "stress") {
      const mib = Number(words[2]);
      if (!Number.isInteger(mib) || mib <= 0) return USAGE;
      return await invoke<string>("runtimes_stress", { domain: words[1], mib });
    }
    return USAGE;
  } catch (error) {
    return typeof error === "string" ? inWords(error) : `The runtimes could not be read: ${inWords(error)}`;
  }
}

function noteId(domain: string): string {
  return `runtime-quarantine-${domain}`;
}

/**
 * The notes of the app about the runtimes, for the panel's `onNote`: one note per domain in quarantine, shown when the panel starts and when a
 * domain enters quarantine, taken away when it leaves; and one note when the configuration file had something wrong in it at start. The notes
 * are the app's, not the AI's, and are never sent.
 */
export function runtimeNotes(listener: (event: NoteEvent) => void): () => void {
  let closed = false;
  let off: (() => void) | undefined;
  // The file is read once, at start, so what was wrong in it is asked once.
  void invoke<string[]>("runtimes_warnings").then(
    (warnings) => {
      if (closed || warnings.length === 0) return;
      listener({
        kind: "show",
        note: { id: CONFIGURATION_NOTE, text: warnings.join("\n"), mark: "the configuration file; nothing was sent" },
      });
    },
    () => {
      // The warnings could not be read: no note is shown; they are in the supervisor's log.
    },
  );
  const sync = async () => {
    try {
      const runtimes = await invoke<Runtime[]>("runtimes_list");
      if (closed) return;
      for (const runtime of runtimes) {
        if (runtime.state !== QUARANTINED) {
          listener({ kind: "remove", id: noteId(runtime.domain) });
          continue;
        }
        const why = runtime.last_failure === null ? "" : ` The last failure: ${failure(runtime)}.`;
        listener({
          kind: "show",
          note: {
            id: noteId(runtime.domain),
            text: `The runtime of ${runtime.domain} failed ${runtime.failures} times in a short time and is in quarantine: it is not started again by itself.${why} To start it: /runtimes start ${runtime.domain}`,
            mark: "the runtimes' supervisor; nothing was sent",
          },
        });
      }
    } catch {
      // The list could not be read: no note is shown, and `/runtimes` says why when asked.
    }
  };
  void sync();
  void listen<string>(QUARANTINE_EVENT, () => void sync()).then((unlisten) => {
    if (closed) unlisten();
    else off = unlisten;
  });
  return () => {
    closed = true;
    off?.();
  };
}
