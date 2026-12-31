import { afterEach, describe, expect, it } from "vitest";
import { toPast, toStates, type Live, type Past } from "./agent-states";
import { setHostLocale } from "./host-texts";

const live = (over: Partial<Live>): Live => ({ id: "mail", made: false, does: "in English", state: "idle", since: null, step: null, why: null, last: null, next: null, ...over });
const past = (over: Partial<Past>): Past => ({ at: "2026-12-31T10:15:00.000Z", step: "new-mail", outcome: "done", code: null, detail: null, ...over });
const one = (over: Partial<Live>) => toStates({ at: "2026-12-31T10:20:00.000Z", agents: [live(over)] }).agents[0];

describe("the agents in the panel's shape", () => {
  afterEach(() => setHostLocale("en"));

  it("says in the language in use what an agent is on and since when", () => {
    setHostLocale("es");
    const said = one({ state: "working", since: "2026-12-31T10:19:00.000Z", step: "mail_search" });
    expect(said).toMatchObject({ state: "working", since: "2026-12-31T10:19:00.000Z", doing: "Buscando en el correo", agent: { name: "Correo", alias: "mail" } });
    expect(said.agent.summary).toMatch(/^Busca y lee tu Gmail/);
  });

  it("gives an idle agent no step and no hour it does not have", () => {
    const said = one({});
    expect(Object.keys(said).sort()).toEqual(["agent", "state"]);
  });

  it("says why an agent is archived, and nothing when nobody said why", () => {
    expect(one({ state: "archived", since: "2026-12-30T10:05:00.000Z", why: "too many notes" })).toMatchObject({ doing: "too many notes" });
    expect(one({ state: "archived", since: "2026-12-30T10:05:00.000Z" })).not.toHaveProperty("doing");
  });

  it("keeps the name and the words of an agent the person made, one named as an own one too", () => {
    expect(one({ id: "contracts", made: true, does: "Read my contracts" }).agent).toMatchObject({ name: "contracts", summary: "Read my contracts" });
    expect(one({ id: "mail", made: true, does: "Mine" }).agent).toMatchObject({ name: "mail", summary: "Mine" });
    expect(one({ id: "constructor", made: true, does: "Mine" }).agent.name).toBe("constructor");
  });

  it("goes round the library's six colours", () => {
    const seven = toStates({ at: "", agents: Array.from({ length: 7 }, (_, i) => live({ id: `a${i}`, made: true })) }).agents;
    expect(seven.map((a) => a.agent.accent_token.slice(-1)).join("")).toBe("1234561");
  });

  it("says a count, a failure's code and a stopped read in words", () => {
    setHostLocale("es");
    expect(toPast(past({ detail: "1 new" }))).toEqual({ at: "2026-12-31T10:15:00.000Z", text: "Buscando correo nuevo en Gmail: 1 correo nuevo", outcome: "done" });
    expect(toPast(past({ detail: "12 new" })).text).toBe("Buscando correo nuevo en Gmail: 12 correos nuevos");
    expect(toPast(past({ outcome: "failed", detail: "stopped, since 1767170000: no network" }))).toMatchObject({ outcome: "failed", detail: "no network" });
    expect(toPast(past({ step: "mail_read", outcome: "failed", code: "tool.timeout" })).detail).toBe("Uno de los pasos de Lumi falló.");
    expect(toPast(past({ step: "mail_read", outcome: "failed", code: "nobody.knows" })).detail).toBe("nobody.knows");
    expect(toPast(past({ step: "agent_answer" }))).toEqual({ at: "2026-12-31T10:15:00.000Z", text: "Respondiendo una pregunta", outcome: "done" });
  });
});
