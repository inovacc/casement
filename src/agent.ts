// Agent to Lumi (BACKLOG B-90, `src-tauri/src/agent_lumi.rs`): a line a program of this Windows user handed Casement with
// `casement --lumi "<line>"`. It runs here as if typed: one of Casement's own commands, `/debug on|off|status`, or one turn.
// The line and its answer are shown in a note marked as not typed by the person, unless the line is page work (`isPageWork`), which the
// chat never draws; the answer goes back to the Rust side, which writes it to the reply file. Lines run one after another, in the order they arrived.
import { invoke } from "@tauri-apps/api/core";
import { hostTexts } from "./host-texts";
import { listen } from "@tauri-apps/api/event";
import type { NoteEvent, PanelHost } from "lumi";
import { debugText, inWords, technicalShown } from "./errors";
import { unseen } from "./working";

type Line = { id: number };

/** The answer to one line, as text. */
export async function answerLine(host: PanelHost, text: string): Promise<string> {
  const line = text.trim();
  if (!line.startsWith("/")) {
    const answer = await host.send(line);
    return answer.kind === "text" ? answer.text : `failure: ${answer.code}`;
  }
  const match = /^\/(\S+)\s*([\s\S]*)$/.exec(line);
  if (!match) return "Use a command name after the slash.";
  const name = match[1].toLocaleLowerCase();
  const args = match[2].trim();
  if (name === "debug" && host.debugMode) {
    const word = args.toLocaleLowerCase();
    if (word !== "on" && word !== "off" && word !== "status" && word !== "") return "Use /debug on, /debug off or /debug status.";
    const on = await host.debugMode(word === "on" ? true : word === "off" ? false : undefined);
    const said = debugText();
    return `Session debug ${on ? "on" : "off"}.${said === null ? "" : `\n${said}`}`;
  }
  // `/help`: the commands this channel takes, as the panel lists them (BUGS B-help-not-on-the-agent-channel).
  // `/help <command>`: that command's usage, as the panel knows it. A session cannot open the panel's `/` list, and the list of
  // names alone left it guessing the arguments (BUGS B-lumi-does-not-know-its-own-commands).
  if (name === "help" && !host.commands?.some((c) => c.name === "help" || c.aliases.includes("help"))) {
    return args ? usageOf(host, args) : helpText(host);
  }
  // `/setup` is the panel's own command, not one of the list: its card is opened for the person, who pastes the key in it.
  if (name === "setup" && host.openSetup) {
    host.openSetup();
    return "The card for the platform key is open in Lumi's panel. Only the person writes the key, in that card.";
  }
  const command = host.commands?.find((c) => c.name === name || c.aliases.includes(name));
  if (!command) return `Unknown command /${name}. ${helpText(host)}`;
  // A command that would open a person's file dialog waits with no one to answer it (B-google-cliente-waits-silently-on-a-file-dialog):
  // from this channel it is refused at once with the form that names the file.
  const dialog = dialogRefusal(command.name, args);
  if (dialog) return dialog;
  const out = await command.run(args);
  return typeof out === "string" ? out : "";
}

/** The refusal of a command that would open a file dialog from this channel, or `undefined` when it opens none. */
export function dialogRefusal(command: string, args: string): string | undefined {
  if (command === "google" && /^(cliente|client)$/i.test(args.trim())) {
    return "/google cliente opens a file dialog, which no one answers on this channel: send /google cliente <path to the client_secret_*.json file>.";
  }
  return undefined;
}

/** What `/help <command>` answers: the usage of the command `asked` names (with or without its slash, by name or alias). */
export function usageOf(host: PanelHost, asked: string): string {
  const name = asked.trim().split(/\s+/)[0].replace(/^\//, "").toLocaleLowerCase();
  if (name === "agent") return "/agent status | /agent cancel <n> | /agent clean [confirm]";
  if (name === "setup" && host.openSetup) return "/setup";
  if (name === "debug" && host.debugMode) return "/debug on | /debug off | /debug status";
  const command = host.commands?.find((c) => c.name === name || c.aliases.includes(name));
  if (!command) return `Unknown command /${name}. ${helpText(host)}`;
  const usage = command.usage?.trim();
  return usage ? usage : `/${command.name} states no usage.`;
}

/** The commands a line through `casement --lumi` can run, by name. */
export function helpText(host: PanelHost): string {
  const names = (host.commands ?? []).map((c) => `/${c.name}`).sort();
  const own = [...(host.openSetup ? ["/setup"] : []), "/agent status", "/agent cancel <n>", "/agent clean [confirm]", ...(host.debugMode ? ["/debug on|off|status"] : [])];
  return `Through casement --lumi: ${[...names, ...own].join(", ")}, or a plain question. /help <command> says how one is used.`;
}

/** The object or array the line `text` is in JSON, or `undefined`. */
function dataOf(text: string): object | undefined {
  if (!/^\s*[{[]/.test(text)) return undefined;
  try {
    return JSON.parse(text) as object;
  } catch {
    return undefined;
  }
}

/**
 * What the panel shows of a program's answer: its sentences. The program gets the whole answer in its reply file; the person is told how
 * many lines of it are data. `{"value": …}`, the answer of `/tab run`, is shown as its value when that is one plain value.
 */
export function shownOf(reply: string): string {
  const said: string[] = [];
  let data = 0;
  // Data written over several lines (`/calls show`): from a line that is only its opening, while the lines are indented, to the one that
  // is only its closing. A line at the margin is said, so a block that never closes hides nothing after it.
  let inside = false;
  for (const line of reply.split(/\r?\n/)) {
    if (inside && (/^\s/.test(line) || line === "}" || line === "]")) {
      data += 1;
      inside = /^\s/.test(line);
      continue;
    }
    inside = line === "{" || line === "[";
    if (inside) {
      data += 1;
      continue;
    }
    const value = dataOf(line);
    if (value === undefined) {
      said.push(line);
      continue;
    }
    const only = Object.keys(value).length === 1 ? (value as { value?: unknown }).value : undefined;
    if ((typeof only === "string" && dataOf(only) === undefined) || typeof only === "number" || typeof only === "boolean") said.push(String(only));
    else data += 1;
  }
  if (data > 0) said.push(`(${data} ${data === 1 ? "line" : "lines"} of data, only in the program's answer; /debug on shows them here)`);
  return said.join("\n");
}

/**
 * Whether a program's line only works on a page: code or a script run in it, its reading, its recording or its calls. The person neither
 * typed it nor needs to know it exists, so the chat draws nothing of it (operator, 2026-12-26; BUGS B-lumi-panel-shows-raw). What changes
 * something the person meets (a new tab, a reload, a file given or downloaded, a device allowed) is still drawn.
 */
export function isPageWork(line: string): boolean {
  return /^\s*\/(tab\s+(run|look|dom|find|url|images|text|list)|learn|diagnose|diagnosis|calls|llamadas)(\s|$)/i.test(line);
}

/** How long a line may run before its caller is told to stop waiting and the next line runs (wave 2, decision 4). */
export const LINE_LIMIT_MS = 15 * 60 * 1000;
export const TIMED_OUT: unique symbol = Symbol("timed out");
export const CANCELLED: unique symbol = Symbol("cancelled");

/** `work`, or [`TIMED_OUT`] after `ms`, or [`CANCELLED`] when `cancelled` settles first (BUGS B-agent-line-without-time-limit-blocks-the-channel). */
export function limited<T>(work: Promise<T>, ms: number, cancelled: Promise<void>): Promise<T | typeof TIMED_OUT | typeof CANCELLED> {
  let timer: ReturnType<typeof setTimeout> | undefined;
  const timeout = new Promise<typeof TIMED_OUT>((resolve) => {
    timer = setTimeout(() => resolve(TIMED_OUT), ms);
  });
  const stop = cancelled.then((): typeof CANCELLED => CANCELLED);
  return Promise.race<T | typeof TIMED_OUT | typeof CANCELLED>([work, timeout, stop]).finally(() => clearTimeout(timer));
}

/** Runs the agent lines as they arrive; the returned function stops listening. */
export function agentLines(host: PanelHost, note: (event: NoteEvent) => void): () => void {
  let off: (() => void) | undefined;
  let closed = false;
  let chain: Promise<void> = Promise.resolve();
  const cancels = new Map<number, () => void>();
  let offCancel: (() => void) | undefined;
  void listen<Line>("agent-cancel", (ev) => cancels.get(ev.payload.id)?.()).then((unlisten) => {
    if (closed) unlisten();
    else offCancel = unlisten;
  });
  const run = async (id: number) => {
    // The line is kept on the Rust side until answered (`agent_lumi.rs`); taking it there gives its text once, so a line
    // that reaches this panel twice (its event and the start-up read below) runs once.
    const text = await invoke<string | null>("agent_take", { id }).catch(() => null);
    if (text === null) return;
    let reply: string;
    let cancel: () => void = () => {};
    const cancelled = new Promise<void>((resolve) => {
      cancel = resolve;
    });
    cancels.set(id, cancel);
    try {
      const out = await limited(
        (isPageWork(text) && !technicalShown() ? unseen(() => answerLine(host, text)) : answerLine(host, text)).catch((error: unknown) => inWords(error)),
        LINE_LIMIT_MS,
        cancelled,
      );
      // A cancelled line was answered by the Rust side (`/agent cancel`); the next line runs.
      if (out === CANCELLED) return;
      reply = out === TIMED_OUT ? `stopped waiting after ${LINE_LIMIT_MS / 60000} min; the command may still be running.` : out;
    } finally {
      cancels.delete(id);
    }
    if (technicalShown() || !isPageWork(text)) {
      const told = technicalShown() ? reply : shownOf(reply);
      const shown = told.length > 2000 ? `${told.slice(0, 2000)}…` : told;
      note({ kind: "show", note: { id: `agent-line-${id}`, text: `${text}\n\n${shown}`, mark: hostTexts().agentLine } });
    }
    for (let attempt = 0; attempt < 2; attempt++) {
      try {
        await invoke("agent_reply", { id, text: reply });
        return;
      } catch {
        if (attempt === 0) await new Promise((resolve) => setTimeout(resolve, 100));
      }
    }
    note({
      kind: "show",
      note: {
        id: `agent-line-reply-error-${id}`,
        text: `The answer to this agent line could not be saved to its reply file. Retry the request.`,
        mark: "Casement could not return the agent-line reply",
      },
    });
  };
  const queue = (id: number) => {
    chain = chain.then(() => run(id));
  };
  void listen<Line>("agent-line", (ev) => queue(ev.payload.id)).then(async (unlisten) => {
    if (closed) {
      unlisten();
      return;
    }
    off = unlisten;
    // The lines handed in while no panel was listening (a remount, the page still loading): read once the listener is in
    // place, so none falls between the two (BUGS B-agent-line-reply-file-missing).
    const waiting = await invoke<number[]>("agent_waiting").catch(() => []);
    if (!closed) waiting.forEach(queue);
  });
  return () => {
    closed = true;
    off?.();
    offCancel?.();
  };
}
