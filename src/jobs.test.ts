import { describe, expect, it } from "vitest";
import { setHostLocale } from "./host-texts";
import { jobNote, type Run } from "./jobs";

const run: Run = {
  seq: 7,
  application: "instagram",
  command: "collect-at-start",
  origin: "unattended",
  started_at: "2026-12-08T10:00:00.000Z",
  ended_at: "2026-12-08T10:04:00.000Z",
  result: "1. Read 12 posts.\n2. Downloaded 3.\n3. Released 3.",
  told_at: null,
};

describe("the note of a job Casement ran by itself", () => {
  it("is named by the run's number, so a second showing takes the first one's place", () => {
    expect(jobNote(run).id).toBe("job-7");
    expect(jobNote({ ...run, seq: 12 }).id).toBe("job-12");
  });

  it("names the application with a capital and the command in its first line", () => {
    const first = jobNote(run).text.split("\n")[0];
    expect(first.startsWith("Instagram ran collect-at-start by itself, ")).toBe(true);
    expect(first.endsWith(".")).toBe(true);
    // The stored stamp is shown as a time of the browser, never as it was stored (the clock itself depends on the machine's zone).
    expect(first).not.toContain("2026-12-08T10:00:00.000Z");
    expect(first).not.toContain("T10:04");
  });

  it("keeps the result whole after an empty line", () => {
    const lines = jobNote(run).text.split("\n");
    expect(lines[1]).toBe("");
    expect(lines.slice(2).join("\n")).toBe(run.result);
    const long = "line\n\n  indented\n".repeat(50);
    expect(jobNote({ ...run, result: long }).text.endsWith(`\n\n${long}`)).toBe(true);
  });

  it("shows a time that is not a date as it was stored, and does not throw", () => {
    const first = jobNote({ ...run, started_at: "not a date", ended_at: "" }).text.split("\n")[0];
    expect(first).toBe("Instagram ran collect-at-start by itself, not a date to .");
    expect(() => jobNote({ ...run, application: "", started_at: "13", ended_at: "T" })).not.toThrow();
  });

  it("says in its mark that Casement ran it, that nobody asked, and where it is kept", () => {
    expect(jobNote(run).mark).toBe("a job Casement ran by itself; nobody asked for it at that moment. Kept in the applications' state (/app state)");
  });
});

describe("the mail agent's note", () => {
  const mail: Run = { ...run, application: "gmail", command: "new-mail", result: "2 new\n- Ana - Hola (25/12 10:00)\n- Rui - Oi (25/12 09:00)" };

  it("says the agent's name, the count and each message, in the person's language", () => {
    setHostLocale("es");
    const [head, empty, ...rest] = jobNote(mail).text.split("\n");
    expect(head).toMatch(/^El agente de correo encontró 2 correos nuevos en Gmail a las /);
    expect(empty).toBe("");
    expect(rest).toEqual(["- Ana - Hola (25/12 10:00)", "- Rui - Oi (25/12 09:00)"]);
    expect(jobNote({ ...mail, result: "1 new\n- Ana - Hola (25/12 10:00)" }).text).toMatch(/encontró 1 correo nuevo /);
    setHostLocale("en");
  });

  it("says that it could not look and why, without the mark the next read begins from", () => {
    const said = jobNote({ ...mail, result: "stopped, since 1766000000: Gmail stopped answering" }).text;
    expect(said).toMatch(/^The mail agent could not look at Gmail at /);
    expect(said.endsWith("\n\nGmail stopped answering")).toBe(true);
    expect(said).not.toContain("1766000000");
    const cut = jobNote({ ...mail, result: "stopped, since 1766000000: Gmail stopped answering\n- Ana - Hola (25/12 10:00)" }).text;
    expect(cut.endsWith("\n\nGmail stopped answering\n- Ana - Hola (25/12 10:00)")).toBe(true);
  });

  it("leaves another command of Gmail with the ordinary note", () => {
    expect(jobNote({ ...mail, command: "sync" }).text.startsWith("Gmail ran sync by itself, ")).toBe(true);
  });
});
