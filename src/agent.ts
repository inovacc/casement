// Agent to Lumi (BACKLOG B-90, `src-tauri/src/agent_lumi.rs`): a line a program of this Windows user handed Casement with
// `casement --lumi "<line>"`. It runs here as if typed: one of Casement's own commands, `/debug on|off|status`, or one turn.
// The line and its answer are shown in a note marked as not typed by the person, and the answer goes back to the Rust side,
// which writes it to the reply file. Lines run one after another, in the order they arrived.
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type { NoteEvent, PanelHost } from "lumi";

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
    return `Session debug ${on ? "on" : "off"}.`;
  }
  const command = host.commands?.find((c) => c.name === name || c.aliases.includes(name));
  if (!command) return `Unknown command /${name}. Through casement --lumi run Casement's own commands, /debug and plain questions.`;
  const out = await command.run(args);
  return typeof out === "string" ? out : "";
}

/** Runs the agent lines as they arrive; the returned function stops listening. */
export function agentLines(host: PanelHost, note: (event: NoteEvent) => void): () => void {
  let off: (() => void) | undefined;
  let closed = false;
  let chain: Promise<void> = Promise.resolve();
  const run = async (id: number) => {
    // The line is kept on the Rust side until answered (`agent_lumi.rs`); taking it there gives its text once, so a line
    // that reaches this panel twice (its event and the start-up read below) runs once.
    const text = await invoke<string | null>("agent_take", { id }).catch(() => null);
    if (text === null) return;
    let reply: string;
    try {
      reply = await answerLine(host, text);
    } catch (error) {
      reply = String(error).replace(/^Error:\s*/, "");
    }
    const shown = reply.length > 2000 ? `${reply.slice(0, 2000)}…` : reply;
    note({ kind: "show", note: { id: `agent-line-${id}`, text: `${text}\n\n${shown}`, mark: "a line a program on this computer handed Lumi through casement --lumi; you did not type it" } });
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
  };
}
