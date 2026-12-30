// The cards of what Lumi proposes (`src-tauri/src/approvals.rs`): the Rust side gives each row as it is kept, and here it becomes
// the panel's card, in the person's language. The PIN goes from the panel's field to the Rust side and is kept nowhere here.

import { invoke } from "@tauri-apps/api/core";
import type { ActionCard, Decision, HostApprovals } from "lumi";
import { hostLocale, type HostLocale } from "./host-texts";

/** How a job stands on the schedule; `null` is a job that is not on it. */
export type Plan = { every_minutes: number | null; at_start: boolean; on: boolean } | null;

/** A row as `approvals_list` gives it. */
export type ProposedRow = {
  id: string;
  version: string;
  change: string;
  target: string | null;
  from: Plan;
  to: Plan;
  status: ActionCard["status"];
  blocked: "no_pin" | "unreadable" | null;
  decidedAt: string | null;
  code: string | null;
  untrusted: boolean;
};

type Words = {
  title: string;
  field: string;
  verbs: Record<string, string>;
  none: string;
  off: (cadence: string) => string;
  start: string;
  every: (minutes: number) => string;
  both: (start: string, every: string) => string;
  noCadence: string;
  untrusted: string;
  blocked: Record<"no_pin" | "unreadable", string>;
};

const WORDS: Record<HostLocale, Words> = {
  en: {
    title: "Change the schedule",
    field: "Schedule",
    verbs: { every: "Schedule it", at_start: "Schedule it", on: "Turn it on", off: "Turn it off", remove: "Remove it" },
    none: "not on the schedule",
    off: (cadence) => `off (${cadence})`,
    start: "when Casement starts",
    every: (minutes) => `every ${minutes} minutes`,
    both: (start, every) => `${start} and ${every}`,
    noCadence: "no set time",
    untrusted: "Proposed after Lumi read text from outside, such as a page or a message.",
    blocked: {
      no_pin: "Approving needs a PIN of 6 to 12 digits. Set one with /lock pin.",
      unreadable: "The PIN cannot be read right now, so nothing can be approved.",
    },
  },
  es: {
    title: "Cambiar la programación",
    field: "Programación",
    verbs: { every: "Programar", at_start: "Programar", on: "Encender", off: "Apagar", remove: "Quitar" },
    none: "no está programada",
    off: (cadence) => `apagada (${cadence})`,
    start: "al abrir Casement",
    every: (minutes) => `cada ${minutes} minutos`,
    both: (start, every) => `${start} y ${every}`,
    noCadence: "sin horario",
    untrusted: "Propuesto después de que Lumi leyó texto de fuera, como una página o un mensaje.",
    blocked: {
      no_pin: "Para aprobar hace falta un PIN de 6 a 12 dígitos. Se pone con /lock pin.",
      unreadable: "Ahora no se puede leer el PIN, así que no se puede aprobar nada.",
    },
  },
  "pt-BR": {
    title: "Mudar a programação",
    field: "Programação",
    verbs: { every: "Programar", at_start: "Programar", on: "Ligar", off: "Desligar", remove: "Remover" },
    none: "não está programada",
    off: (cadence) => `desligada (${cadence})`,
    start: "ao abrir o Casement",
    every: (minutes) => `a cada ${minutes} minutos`,
    both: (start, every) => `${start} e ${every}`,
    noCadence: "sem horário",
    untrusted: "Proposto depois que a Lumi leu texto de fora, como uma página ou uma mensagem.",
    blocked: {
      no_pin: "Para aprovar é preciso um PIN de 6 a 12 dígitos. Ele é definido com /lock pin.",
      unreadable: "Não dá para ler o PIN agora, então nada pode ser aprovado.",
    },
  },
};

function planWords(plan: Plan, w: Words): string {
  if (!plan) return w.none;
  const every = plan.every_minutes === null ? null : w.every(plan.every_minutes);
  const cadence = plan.at_start ? (every ? w.both(w.start, every) : w.start) : (every ?? w.noCadence);
  return plan.on ? cadence : w.off(cadence);
}

/** The panel's card of a row. */
export function cardOf(row: ProposedRow): ActionCard {
  const w = WORDS[hostLocale()];
  return {
    id: row.id,
    version: row.version,
    title: w.title,
    verb: w.verbs[row.change] ?? w.title,
    destructive: row.change === "remove",
    impact: "high",
    by: { kind: "agent", name: "Lumi" },
    ...(row.target ? { target: row.target } : {}),
    changes: [{ field: w.field, from: planWords(row.from, w), to: planWords(row.to, w) }],
    ...(row.untrusted ? { notes: [w.untrusted] } : {}),
    ...(row.blocked ? { cannotConfirm: w.blocked[row.blocked] } : {}),
    status: row.status,
    ...(row.decidedAt ? { decidedAt: row.decidedAt } : {}),
    ...(row.code ? { code: row.code } : {}),
  };
}

/** The panel's approvals; `subscribe` is how the panel's side listens to an event of the application. */
export function hostApprovals(subscribe: (name: string, listener: () => void) => () => void): HostApprovals {
  return {
    list: async () => (await invoke<ProposedRow[]>("approvals_list")).map(cardOf),
    onChange: (listener) => subscribe("approvals-changed", () => listener()),
    decide: (id, presented, version) =>
      invoke<Decision>("approvals_decide", { id, version, credential: "credential" in presented ? presented.credential : null }),
    decline: (id) => invoke<Decision>("approvals_decline", { id }),
  };
}
