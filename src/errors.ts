// An error as the person reads it: what happened and what to do, with no code, trace, JSON or address (specs lumi/spec/32
// CMP-002 and CMP-003; BUGS B-raw-json-and-error-text-in-lumi-notes). Most errors already arrive from the Rust side as a
// sentence and stay as they are. What changes is the technical fragment inside one, in its place, so the sentence around it
// keeps saying what was being done: "C:\a.md cannot be read: The system cannot find the file specified. (os error 2)" (a real
// reply, D:\casement\agent\m7.txt). The technical text is shown only while `/debug` is on; turning it on shows the last one.
//
// The forms are the ones the libraries write, read in their sources: std::io (`(os error N)`), reqwest 0.12 and ureq 3.5,
// rusqlite 0.41, serde_json (`at line N column N`), Tauri 2.12's calls, and Windows' own errors (`(0x8…)`).

/** What happened, worded to stand inside a sentence, and what to do. */
type Told = [happened: string, then: string];
type Kind = { find: RegExp; tell: Told | ((match: RegExpMatchArray) => Told) };

const REPORT = "This is a defect of Casement: /debug on shows the technical text to report.";
const REPEATS = "Ask again; if it repeats, /debug on shows the technical text to report.";
const SOON = "Ask again in a moment.";
const NO_ANSWER: Told = ["the service did not answer", "Check the internet connection and ask again."];
const MOVED = "Check that it was not moved or renamed.";
const IN_USE: Told = ["another program has it open", "Close that program and ask again."];
const FULL: Told = ["the disk is full", "Free some space and ask again."];

/** Windows' error numbers a person can do something about. */
const WINDOWS: Record<string, Told> = {
  2: ["it is not there", MOVED],
  3: ["its folder is not there", MOVED],
  5: ["Windows did not allow it", "Another program may be using it, or this Windows user has no permission there."],
  32: IN_USE,
  33: IN_USE,
  39: FULL,
  112: FULL,
};

function windows(code: string): Told {
  const n = Number(code);
  // Sockets (10050 to 10065) and names (11001 to 11004).
  if ((n >= 10050 && n <= 10065) || (n >= 11001 && n <= 11004)) return ["the connection failed", NO_ANSWER[1]];
  return WINDOWS[code] ?? [`Windows refused it (code ${code})`, REPEATS];
}

const refused = (match: RegExpMatchArray): Told => [`the service answered with an error (${match[1]})`, SOON];

/** The first kind found in a text is the one told. The network's go with the address they name, which can carry a token. */
const KINDS: Kind[] = [
  { find: /HTTP status (?:client|server) error \((\d{3})[^)]*\)(?: for url \([^)]*\))?/, tell: refused },
  { find: /\bhttp status: (\d{3})\b/, tell: refused },
  { find: /\berror decoding response body(?: for url \([^)]*\))?(?:: .*)?/s, tell: ["the answer of the service could not be read", SOON] },
  {
    find: /\b(?:error sending request|error following redirect|request or response body error|operation timed out)(?: for url \([^)]*\))?(?:: .*)?/s,
    tell: NO_ANSWER,
  },
  { find: /\b(?:host not found|connection failed|timeout: \w+)\b/, tell: NO_ANSWER },
  { find: /\bdatabase (?:table |schema )?is locked\b/, tell: ["the database is busy with another job", SOON] },
  { find: /\b(?:database disk image is malformed|file is not a database)\b/, tell: ["the database file is damaged", "Leave the file as it is and report it."] },
  {
    find: /\b(?:no such (?:table|column): [^\s()]+(?: in .* at offset \d+)?|(?:UNIQUE|NOT NULL|FOREIGN KEY|CHECK) constraint failed(?:: [^()\n]*)?|attempt to write a readonly database|Query returned no rows|Invalid column (?:type|name|index)[^()\n]*)/s,
    tell: ["the database refused it", REPORT],
  },
  { find: /\binvalid args `.*$/s, tell: ["Casement could not start it", REPORT] },
  {
    find: /\b(?:command \S+ not (?:found|allowed by ACL)|command not allowed on any .*|\S+ not allowed on (?:window|origin) .*)$/is,
    tell: ["this version of Casement does not have that action", REPORT],
  },
  { find: /\b(?:window|webview) not found\b/, tell: ["that page is closed", "Open it and ask again."] },
  {
    find: /\b(?:invalid (?:type|value|length|number|escape|unicode code point)|unknown (?:field|variant)|(?:missing|duplicate) field|expected|trailing|EOF while parsing|key must be|control character|number out of range|recursion limit)\b[^\n]*? at line \d+ column \d+/,
    tell: ["what was read is not in the form Casement expects", REPEATS],
  },
  { find: /(?:\b(?:io|IO error): )?[^:(.\n]*\.?\s*\(os error (\d+)\)/, tell: (match) => windows(match[1]) },
  { find: /(?:WebView2 error: )?(?:\bWindowsError\(.*\)|[^:(.\n]*\.?\s*\(0x[0-9A-F]{8}\))/is, tell: ["Windows refused it", REPEATS] },
  { find: /^(?:TypeError|ReferenceError|RangeError|SyntaxError): .*$/s, tell: ["something in Casement's own window failed", REPORT] },
  // Not a sentence, and nothing above knows it: JSON, or a value of the program written out.
  { find: /^\s*[{[].*[}\]]\s*$|^.*(?:\[object \w+\]|\b\w+\(\w+ \{).*$/s, tell: ["Casement could not do it", REPORT] },
];

/** The error's own text, before it is changed. */
function raw(error: unknown): string {
  if (typeof error === "object" && error !== null && !(error instanceof Error)) {
    const message = (error as { message?: unknown }).message;
    return typeof message === "string" ? message : (JSON.stringify(error) ?? String(error));
  }
  return String(error).replace(/^Error:\s*/, "");
}

/** `text` with its technical fragment told in words, or as it is when it has none. */
function sentence(text: string): string {
  for (const kind of KINDS) {
    const match = text.match(kind.find);
    if (match === null || match.index === undefined) continue;
    const [happened, then] = typeof kind.tell === "function" ? kind.tell(match) : kind.tell;
    const before = text.slice(0, match.index).trimEnd();
    const starts = before === "" || /[.!?]$/.test(before);
    const space = before === "" || before.endsWith("(") ? "" : " ";
    let told = before + space + (starts ? happened.charAt(0).toUpperCase() + happened.slice(1) : happened) + text.slice(match.index + match[0].length);
    // A fragment that ran to the end of the text took the bracket that closed it.
    if ((told.match(/\(/g) ?? []).length > (told.match(/\)/g) ?? []).length) told += ")";
    told = told.trimEnd();
    return `${/[.!?]$/.test(told) ? told : `${told}.`} ${then}`;
  }
  return text;
}

/** The technical text, without what an address or a credential in it could carry. */
function redacted(text: string): string {
  return text
    .replace(/(https?:\/\/)[^\s/@)]*@/g, "$1")
    .replace(/(https?:\/\/[^\s?#)]*)[?#][^\s)]*/g, "$1?…")
    .replace(/\b(bearer\s+|(?:token|secret|password|key)\s*[=:]\s*)\S+/gi, "$1…")
    .slice(0, 2000);
}

let shown = false;
let last: string | null = null;
let hears: ((text: string) => void) | undefined;

/** `error` as the person is told it; while `/debug` is on, with its technical text below. */
export function inWords(error: unknown): string {
  const text = raw(error);
  const told = sentence(text);
  if (told === text) return text;
  last = redacted(text);
  hears?.(last);
  return shown ? `${told}\nTechnical text: ${last}` : told;
}

/** Follows `/debug`: whether the technical text is shown from now on. */
export function showTechnical(on: boolean): void {
  shown = on;
}

/** Whether `/debug` is on. */
export function technicalShown(): boolean {
  return shown;
}

/**
 * Calls `listener` with each technical text. The bar and the panel are two webviews, each with its own copy of this module, and `/debug` belongs to
 * the panel: the bar sends its texts there (`bar.ts`), and the panel keeps them with `keepTechnical`.
 */
export function onTechnical(listener: (text: string) => void): void {
  hears = listener;
}

/** Keeps `text` as the last technical text: one the bar sent. */
export function keepTechnical(text: string): void {
  last = text;
}

/** The technical text of the last error told in words, while `/debug` is on. */
export function technicalText(): string | null {
  return shown ? last : null;
}

/** Why the desktop hand is not there although `/debug` is on, or `null`. */
let noHand: string | null = null;

/** What `/debug` shows while it is on: that the desktop hand did not start, and the technical text of the last error. */
export function debugText(): string | null {
  if (!shown) return null;
  const said = [];
  if (noHand !== null) said.push(`The desktop hand is not on, so /hand and /learn will refuse. ${noHand}`);
  if (last !== null) said.push(`Technical text of the last error: ${last}`);
  return said.length === 0 ? null : said.join("\n");
}

/**
 * `/debug on|off`, or its state. It is two things: the technical text, which is the panel's own, and the desktop hand (`hand`), another program
 * that may not start. The text never waits for the hand: `/debug` is on without it, and `debugText` says that the hand is not.
 */
export async function switchDebug(enabled: boolean | undefined, hand: (enabled?: boolean) => Promise<boolean>): Promise<boolean> {
  if (enabled === undefined) {
    // After a reload of the panel only the other side remembers.
    shown = shown || (await hand());
    return shown;
  }
  shown = enabled;
  noHand = null;
  try {
    await hand(enabled);
  } catch (error) {
    noHand = redacted(raw(error));
  }
  return enabled;
}

/**
 * A command's answer as the person is told it. Many commands give a refusal back as their answer instead of failing, so `inWords` never saw it:
 * one line that carries a code of Windows is told in words. A longer answer, or data, is content and stays as it is.
 */
export function answerInWords(answer: string): string {
  const line = answer.trim();
  const refusal = !line.includes("\n") && !/^[{[]/.test(line) && /\((?:os error \d+|0x[0-9A-F]{8})\)/i.test(line);
  return refusal ? inWords(line) : answer;
}
