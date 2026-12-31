// What Lumi's agents do now and what they did, in the panel's shape (`src-tauri/src/team_live.rs`, BACKLOG B-161): the Rust side
// gives ids, hours and codes, and this side says them in the language in use.
import { invoke } from "@tauri-apps/api/core";
import type { AgentPast, AgentState, AgentStates, PanelHost } from "lumi";
import { codeWords } from "./code-words";
import { hostLocale, toolWords, type HostLocale } from "./host-texts";

/** One step an agent ended (`team_live::Past`). */
export type Past = { at: string; step: string; outcome: "done" | "failed" | "stopped"; code: string | null; detail: string | null };
/** One agent now (`team_live::Live`). */
export type Live = {
  id: string;
  made: boolean;
  does: string;
  state: "working" | "idle" | "archived";
  since: string | null;
  step: string | null;
  why: string | null;
  last: Past | null;
  next: string | null;
};
export type LiveStates = { at: string; agents: Live[] };

/** How many colours the library has for agents (`--lumi-agent-1` to `-6`). */
const COLOURS = 6;

type Said = Record<HostLocale, string>;
const say = (en: string, es: string, pt: string): Said => ({ en, es, "pt-BR": pt });

/** Casement's own agents: their name and what each does. One the person made has its own name and words. */
const OWN: Record<string, { name: Said; does: Said }> = {
  mail: {
    name: say("Mail", "Correo", "E-mail"),
    does: say(
      "Searches and reads your Gmail and the mail kept on this computer.",
      "Busca y lee tu Gmail y el correo guardado en este equipo.",
      "Busca e lê o seu Gmail e os e-mails guardados neste computador.",
    ),
  },
  instagram: {
    name: say("Instagram", "Instagram", "Instagram"),
    does: say("Looks through the Instagram posts you saved.", "Mira las publicaciones que guardaste en Instagram.", "Olha as publicações que você salvou no Instagram."),
  },
  hunter: {
    name: say("Hiring", "Selección", "Seleção"),
    does: say(
      "Says who evaluated you in each hiring process and how it went.",
      "Dice quién te evaluó en cada proceso de selección y cómo fue.",
      "Diz quem avaliou você em cada processo seletivo e como foi.",
    ),
  },
  peers: {
    name: say("Other Lumis", "Otras Lumis", "Outras Lumis"),
    does: say("Asks the other Lumis on this computer for what they keep.", "Pregunta a las otras Lumis de este equipo por lo que guardan.", "Pergunta às outras Lumis deste computador o que elas guardam."),
  },
  "web-pages": {
    name: say("Web pages", "Páginas web", "Páginas web"),
    does: say(
      "Works on the pages of the applications: searches in one, reads its scripts, opens an address.",
      "Trabaja en las páginas de las aplicaciones: busca en una, lee sus comandos, abre una dirección.",
      "Trabalha nas páginas dos aplicativos: busca em uma, lê os comandos dela, abre um endereço.",
    ),
  },
};

const COUNT = {
  one: say("1 new email", "1 correo nuevo", "1 e-mail novo"),
  many: say("new emails", "correos nuevos", "e-mails novos"),
};

/** The mail job's count in words; nothing for any other result. */
function countOf(result: string | null): string | undefined {
  const count = /^(\d+) new$/.exec(result ?? "")?.[1];
  return count && (count === "1" ? COUNT.one[hostLocale()] : `${count} ${COUNT.many[hostLocale()]}`);
}

/** A step in words. A count is said beside it, where the list of the agents shows it; a failure's code and a longer result go under it. */
export function toPast(past: Past): AgentPast {
  const text = toolWords(past.step);
  const count = countOf(past.detail);
  if (count) return { at: past.at, text: `${text}: ${count}`, outcome: past.outcome };
  const detail = past.code ? (codeWords(past.code) ?? past.code) : past.detail?.replace(/^stopped, since -?\d+: /, "");
  return { at: past.at, text, outcome: past.outcome, ...(detail ? { detail } : {}) };
}

function toState(live: Live, index: number): AgentState {
  const own = Object.prototype.hasOwnProperty.call(OWN, live.id) && !live.made ? OWN[live.id] : undefined;
  const locale = hostLocale();
  const doing = live.state === "archived" ? live.why : live.step && toolWords(live.step);
  return {
    agent: {
      id: live.id,
      role: "agent",
      name: own?.name[locale] ?? live.id,
      alias: live.id,
      icon: "agent",
      accent_token: `--lumi-agent-${(index % COLOURS) + 1}`,
      summary: own?.does[locale] ?? live.does,
    },
    state: live.state,
    ...(live.since ? { since: live.since } : {}),
    ...(doing ? { doing } : {}),
    ...(live.last ? { last: toPast(live.last) } : {}),
    ...(live.next ? { next: live.next } : {}),
  };
}

export function toStates(live: LiveStates): AgentStates {
  return { at: live.at, agents: live.agents.map(toState) };
}

/** The part of the panel's host that shows the agents; `subscribe` listens to an event of the shell. */
export function agentHost(subscribe: (name: string, listener: (states: LiveStates) => void) => () => void): Pick<PanelHost, "agentStates" | "onAgentStates" | "agentHistory" | "archiveAgent" | "restoreAgent"> {
  return {
    agentStates: async () => toStates(await invoke<LiveStates>("team_states")),
    onAgentStates: (listener) => subscribe("agent-states", (live) => listener(toStates(live))),
    agentHistory: async (agent) => (await invoke<Past[]>("team_history", { agent })).map(toPast),
    archiveAgent: (agent) => invoke<void>("team_archive", { agent, archive: true }),
    restoreAgent: (agent) => invoke<void>("team_archive", { agent, archive: false }),
  };
}
