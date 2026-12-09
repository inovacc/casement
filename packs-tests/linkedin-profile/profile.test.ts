/**
 * @vitest-environment jsdom
 * @vitest-environment-options {"url": "https://www.linkedin.com/in/elena-exemplo/"}
 */
// An earlier application's LinkedIn profile reader (`adjust/linkedin/profile/`, copied at 6210583) run the way Casement runs
// it (`adjust.rs` `linkedin_profile`: the four libraries, no `pack`, so the synchronous profile reading) over that
// application's own invented fixtures, in jsdom where it used its own parser. Every name and company in them is invented.
import { describe, expect, it } from "vitest";
import dom from "../../adjust/linkedin/profile/dom.js?raw";
import sections from "../../adjust/linkedin/profile/sections.js?raw";
import entries from "../../adjust/linkedin/profile/entries.js?raw";
import state from "../../adjust/linkedin/profile/state.js?raw";
import profile from "../../adjust/linkedin/profile/profile.js?raw";
import es from "./profile-es.html?raw";
import ptbr from "./profile-ptbr.html?raw";
import limited from "./profile-limited.html?raw";

type Profile = {
  state: string;
  name: string;
  headline: string;
  location: string;
  current: { title: string; company: string } | null;
  experience: { title: string; company: string; end?: string }[];
};

const load = (html: string) => {
  document.documentElement.innerHTML = html.replace(/^[\s\S]*?<html[^>]*>/i, "").replace(/<\/html>[\s\S]*$/i, "");
};
const body = (args: string, pack = "") => `var __packArgs = ${args};\n${pack}\n${dom}\n;\n${sections}\n;\n${entries}\n;\n${state}\n;\nreturn (\n${profile}\n);`;
const read = (html: string): Profile => {
  load(html);
  return JSON.parse(JSON.stringify(new Function(body("{}"))()));
};

describe("a LinkedIn profile read for the hunter", () => {
  it("gives the name, headline, place, current role and experience in Spanish", () => {
    const p = read(es);
    expect(p.state).toBe("ok");
    expect([p.name, p.headline, p.location]).toEqual(["Elena Exemplo", "Ingeniera de datos", "Madrid, España"]);
    expect(p.current).toEqual({ title: "Ingeniera de datos", company: "Acme Ltda" });
    expect(p.experience[0]).toMatchObject({ company: "Acme Ltda", end: "actualidad" });
  });

  it("in the full reading scrolls with the pack it is given, then answers the page as full", async () => {
    load(es);
    let scrolls = 0;
    (globalThis as any).__scroll = () => { scrolls++; };
    const pack = `var pack = { scrollStep: function () { __scroll(); return Promise.resolve(); }, sleep: function () { return Promise.resolve(); } };`;
    const p = JSON.parse(JSON.stringify(await new Function(body(`{ mode: "full", steps: "2" }`, pack))())) as Profile & { page: string };
    expect(p.page).toBe("full");
    expect(p.current).toEqual({ title: "Ingeniera de datos", company: "Acme Ltda" });
    expect(scrolls).toBeGreaterThan(0);
  });

  it("reads a Portuguese profile and a limited one without guessing", () => {
    const p = read(ptbr);
    expect([p.state, p.name, p.headline]).toEqual(["ok", "Carla Exemplo", "Engenheira de Dados | Python"]);
    expect(p.experience.length).toBeGreaterThan(0);
    const l = read(limited);
    expect(l.state, "a profile the viewer sees in part").toBe("limited");
    expect(l.experience).toEqual([]);
  });
});
