// What a person reads when something fails. Each left side is a text a library writes, or a real reply of the application.
import { afterEach, describe, expect, it } from "vitest";
import { answerInWords, debugText, inWords, showTechnical, switchDebug, technicalShown, technicalText } from "./errors";

afterEach(() => showTechnical(false));

describe("an error in words", () => {
  it("keeps what was being done and says the rest in words", () => {
    expect(inWords("C:\\notes\\no-existe.md cannot be read: The system cannot find the file specified. (os error 2)")).toBe(
      "C:\\notes\\no-existe.md cannot be read: it is not there. Check that it was not moved or renamed.",
    );
    expect(inWords("The setting could not be saved (O arquivo já está sendo usado por outro processo. (os error 32)); nothing changed.")).toBe(
      "The setting could not be saved (another program has it open); nothing changed. Close that program and ask again.",
    );
    expect(inWords("The mail could not be read (database is locked).")).toBe("The mail could not be read (the database is busy with another job). Ask again in a moment.");
  });

  it("starts the sentence itself when the error is only the technical text", () => {
    expect(inWords("Access is denied. (os error 5)")).toMatch(/^Windows did not allow it\. /);
    expect(inWords("Nothing was saved. There is not enough space on the disk. (os error 112)")).toMatch(/^Nothing was saved\. The disk is full\. /);
  });

  it("says no address of a service, and no code of the program", () => {
    const told = [
      "error sending request for url (https://gmail.googleapis.com/x?access_token=abc)",
      "Google did not answer: io: No connection could be made. (os error 10061)",
      "HTTP status client error (404 Not Found) for url (https://example.com/?key=abc)",
      "no such column: seen in SELECT count(*) FROM message WHERE seen at offset 41",
      "invalid args `address` for command `tab_new`: invalid type: map, expected a string",
      "Command tab_new not found",
      "expected value at line 1 column 1",
      "The page could not be read: WebView2 error: WindowsError(Error { code: HRESULT(0x8007139F), message: \"x\" })",
      "The group or resource is not in the correct state. (0x8007139F)",
      '{"code":7,"why":"x"}',
    ].map(inWords);
    for (const text of told) {
      expect(text).not.toMatch(/https?:|abc|SELECT|`|0x|HRESULT|\{|os error|line \d+ column|Command tab_new/);
      expect(text).toMatch(/^[A-Z].*\. .+\.$/s);
    }
    expect(told[1]).toMatch(/^Google did not answer: the connection failed\. /);
    expect(told[2]).toContain("(404)");
  });

  it("leaves a sentence as it is", () => {
    for (const text of ["Unknown application: x", "The active tab shows no page.", "Use /tab url.", "No element matches li::before."]) expect(inWords(text)).toBe(text);
    expect(inWords(new Error("The active tab shows no page."))).toBe("The active tab shows no page.");
    expect(inWords({ message: "The active tab shows no page." })).toBe("The active tab shows no page.");
  });

  it("shows the technical text only while /debug is on, without what an address carries", () => {
    const failed = "error sending request for url (https://gmail.googleapis.com/x?access_token=abc)";
    expect(inWords(failed)).not.toContain("Technical text");
    expect(technicalText()).toBeNull();
    showTechnical(true);
    expect(technicalText()).toBe("error sending request for url (https://gmail.googleapis.com/x?…)");
    expect(inWords(failed)).toContain("\nTechnical text: error sending request for url (https://gmail.googleapis.com/x?…)");
  });
});

describe("/debug", () => {
  const starts = (enabled?: boolean) => Promise.resolve(enabled ?? false);
  const refuses = () => Promise.reject("The desktop hand could not start: Motus v0.3.5 ended before it answered (exit code: 0)");

  it("shows the technical text though the desktop hand does not start, and says why it did not", async () => {
    expect(await switchDebug(true, refuses)).toBe(true);
    expect(technicalShown()).toBe(true);
    expect(debugText()).toContain("The desktop hand is not on, so /hand and /learn will refuse. The desktop hand could not start: Motus v0.3.5");
    expect(await switchDebug(undefined, starts)).toBe(true);
    await switchDebug(true, starts);
    expect(debugText() ?? "").not.toContain("desktop hand");
  });
  it("is off after /debug off, whatever the hand answers", async () => {
    await switchDebug(true, starts);
    expect(await switchDebug(false, refuses)).toBe(false);
    expect(technicalShown()).toBe(false);
    expect(debugText()).toBeNull();
  });
  it("is what the other side remembers after the panel is loaded again", async () => {
    expect(await switchDebug(undefined, () => Promise.resolve(true))).toBe(true);
    expect(technicalShown()).toBe(true);
  });
});

describe("a command that gives its refusal back as an answer", () => {
  it("is told in words when its one line carries a code of Windows", () => {
    const told = answerInWords("The file could not be read (The system cannot find the path specified. (os error 3)); nothing was sent.");
    expect(told).not.toMatch(/os error|system cannot/);
    expect(told).toContain("nothing was sent");
    expect(answerInWords("The window did not open (0x80070005).")).not.toContain("0x");
  });
  it("leaves content as it is: several lines, data, and a line with no code", () => {
    for (const content of [
      "2 errors kept:\nno-existe.md (os error 2)\nother",
      '{"value":"C:\\\\x (os error 2)"}',
      "Session debug on.",
      "",
      "  Kept 4 turns.  ",
    ]) expect(answerInWords(content)).toBe(content);
  });
});
