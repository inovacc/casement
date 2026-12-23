// The host commands of the domains' tools: `/tools` and `/tools call <name> [json]`. The Rust side (`src-tauri/src/tools.rs`) holds the
// registry Lumi's catalogue is built from and routes a call to the tool's domain, starting its runtime with no tab open. A call made here
// runs no turn and nothing of it is sent to the AI: it is the same path a turn's tool call takes, asked by the person, and it is recorded
// as a step of the audit history with counts and no content.
import { invoke } from "@tauri-apps/api/core";
import { inWords } from "./errors";

type Tool = { name: string; domain: string; class: string; request: string; description: string };
type Listing = { registry: number; tools: Tool[] };
/** `items` names the member of `result` that holds the items; `history` is said when the call's record could not be finished. */
export type Called = { tool: string; domain: string; found: number; read: number; items: string; result: unknown; history?: string; notices?: string[] };

/**
 * The fixed line of a result that was cut (the Lumi specification, R-02.95 and R-02.98). A paged tool offers a token for the next page;
 * a tool with a cap of its own and nothing to page (a page's listing) says how many were returned, of how many, and how many were left out.
 */
export function cutLine(result: Record<string, unknown>): string | null {
  if (result.truncated !== true) return null;
  if (typeof result.continuation_token === "string") return "More follow this page: the result carries a continuation_token for the next one.";
  return `This result was cut: ${result.returned_items} of ${result.total_items} returned, ${result.omitted} left out. There is no next page to ask for.`;
}

const USAGE = "Usage: /tools [call <name> [json]]";
/** The longest answer of a call shown in the panel when it is not a list; the rest is counted, not shown. */
const SHOWN_CHARS = 1500;
/** The members of an item that head its line, in this order, when it has them. */
const HEAD = ["title", "company", "place"];

async function list(): Promise<string> {
  const { tools } = await invoke<Listing>("tools_list");
  if (tools.length === 0) return "No domain offers a tool.";
  const lines = tools.map((t) => `  ${t.name}  domain ${t.domain}  ${t.class}  request ${t.request}`);
  return [`Tools of the domains: ${tools.length}. Lumi's list is built from these.`, ...lines, "/tools call <name> [json] calls one with no AI."].join("\n");
}

/** A stored time (Unix seconds) as the local date, `YYYY-MM-DD`. */
function day(secs: number): string {
  const d = new Date(secs * 1000);
  const two = (n: number) => String(n).padStart(2, "0");
  return `${d.getFullYear()}-${two(d.getMonth() + 1)}-${two(d.getDate())}`;
}

/** One item as a line: its naming members, the day it was saved when it has one, and its link (a posting) or its address (a page) beneath. */
export function line(item: Record<string, unknown>, n: number): string {
  const head = HEAD.map((member) => item[member]).filter((value): value is string => typeof value === "string" && value !== "");
  if (typeof item.saved_at === "number") head.push(`saved ${day(item.saved_at)}`);
  const first = `${n}) ${head.length === 0 ? "(no name)" : head.join("  ·  ")}`;
  const where = [item.link, item.url].find((value): value is string => typeof value === "string" && value !== "");
  return where === undefined ? first : `${first}\n   ${where}`;
}

/** The result as the person reads it: a short list when it holds items, its JSON text otherwise. */
export function shown(called: Called): string[] {
  const result = called.result as Record<string, unknown> | null;
  const items = result !== null && typeof result === "object" ? result[called.items] : undefined;
  if (Array.isArray(items)) {
    const lines = items.map((item, i) => line((item ?? {}) as Record<string, unknown>, i + 1));
    const cut = result === null ? null : cutLine(result);
    if (cut !== null) lines.push(cut);
    return lines;
  }
  const text = JSON.stringify(called.result);
  return [text.length > SHOWN_CHARS ? `${text.slice(0, SHOWN_CHARS)}… (${text.length - SHOWN_CHARS} more characters)` : text];
}

async function call(name: string, json: string): Promise<string> {
  let args: unknown = null;
  if (json !== "") {
    try {
      args = JSON.parse(json);
    } catch {
      return `The arguments are not JSON: ${json}`;
    }
  }
  const called = await invoke<Called>("tools_call", { name, args });
  const lines = [`${called.tool} answered through the ${called.domain} runtime: found ${called.found}, read ${called.read}. /history shows the step; /runtimes shows the runtime.`, ...shown(called)];
  // R-02.94: what the read removed, in the shell's fixed words (the tool's label, the kind and the count; never the content).
  if (Array.isArray(called.notices)) lines.push(...called.notices);
  if (typeof called.history === "string") lines.push(called.history);
  return lines.join("\n");
}

/**
 * `/tools`: every tool the domains declare, with its domain, whether it reads or writes and the request it is. `/tools call <name> [json]`:
 * calls one by hand through its domain's runtime, with the JSON object as its arguments.
 */
export async function toolsCommand(args: string): Promise<string> {
  const text = args.trim();
  try {
    if (text === "") return await list();
    const match = /^call\s+(\S+)(?:\s+(.+))?$/s.exec(text);
    if (match === null) return USAGE;
    return await call(match[1], (match[2] ?? "").trim());
  } catch (error) {
    return typeof error === "string" ? inWords(error) : `The tool could not be called: ${inWords(error)}`;
  }
}
