import { describe, expect, it } from "vitest";
import { DIAGNOSE_ACT_USAGE, parseAct, splitCommand } from "./diagnose";

describe("parseAct", () => {
  it("takes the target, the seconds and the command in that order, each optional but the command", () => {
    expect(parseAct("@jira /jira rovo open newtab")).toEqual({ target: "jira", seconds: null, command: "/jira rovo open newtab" });
    expect(parseAct("@whatsapp:work 20 /tab url")).toEqual({ target: "whatsapp:work", seconds: "20", command: "/tab url" });
    expect(parseAct("15 /tab url")).toEqual({ target: null, seconds: "15", command: "/tab url" });
    expect(parseAct("  /tab url  ")).toEqual({ target: null, seconds: null, command: "/tab url" });
  });

  it("keeps seconds out of range for the Rust side to refuse, and refuses a missing or slashless command", () => {
    expect(parseAct("999 /tab url")).toEqual({ target: null, seconds: "999", command: "/tab url" });
    for (const bad of ["", "@jira", "@jira 10", "tab url", "/", "10"]) expect(parseAct(bad)).toBe(DIAGNOSE_ACT_USAGE);
  });
});

describe("splitCommand", () => {
  it("splits the name from its arguments and lower-cases the name", () => {
    expect(splitCommand("/jira rovo open newtab")).toEqual(["jira", "rovo open newtab"]);
    expect(splitCommand("/TAB")).toEqual(["tab", ""]);
    expect(splitCommand("/tab run @jira 1 + 1")).toEqual(["tab", "run @jira 1 + 1"]);
  });
});
