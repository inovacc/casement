// Lumi's panel, mounted through the web entry package `lumi` with a PanelHost whose send runs one turn of the library's
// engine on the Rust side. The stylesheets are not re-exported by the entry (its README, "Limit: the stylesheet"), so they
// are read by path from the library's folder.
import "../shared/specs/lumi/core/web/tokens/src/tokens.scss";
import "../shared/specs/lumi/core/web/tokens/src/tokens-3.scss";
import "../shared/specs/lumi/core/web/tokens/src/agents.scss";
import "../shared/specs/lumi/core/web/panel/src/panel.scss";
import "../shared/specs/lumi/core/web/panel/src/team.scss";
import "../shared/specs/lumi/core/web/panel/src/panel-3.scss";
import "./styles.css";
import { createRoot } from "react-dom/client";
import { invoke } from "@tauri-apps/api/core";
import { startTheme } from "./theme";
import { listen } from "@tauri-apps/api/event";
import { measureCommand } from "./measure";
import { historyCommand } from "./history";
import { quickQuestions } from "./quick";
import { runtimeNotes, runtimesCommand } from "./runtimes";
import { postingsCommand } from "./postings";
import { toolsCommand } from "./tools";
import { packsCommand } from "./packs";
import { shellNotes, startupCommand } from "./shell";
import { LOOK_CHANGED, preferencesCommands } from "./preferences";
import { hostTexts, setHostLocale, toolWords, withSourceWords } from "./host-texts";
import { withWorking, workingNotes } from "./working";
import { openVaultBank, openVaultLogin, VaultLogin, type Bank } from "./vault-login";
import { ActionPicker, pickSources, type Offer } from "./action-picker";
import { agentLines } from "./agent";
import { agentHost } from "./agent-states";
import { hostApprovals } from "./approvals";
import { attachments } from "./images";
import { voice } from "./voice";
import { appMentions, type NamedApp } from "./mentions";
import { jobNotes } from "./jobs";
import { dropNotes } from "./drop";
import { DIAGNOSE_ACT_USAGE, parseAct, splitCommand } from "./diagnose";
import { parseSchedule, SCHEDULE_USAGE } from "./schedule";
import { appNames, completeApp, pickTarget, type AppRow } from "./sites";
import { parseAccount } from "./accounts";
import { LOCK_USAGE, parseLock } from "./lock";
import { LockForm, openLockForm } from "./lock-form";
import { endPageValue, openPageValue, PageValue, type ValueAsk } from "./page-value";
import { codeWords } from "./code-words";
import { openPlatformSetup, PlatformSetup, READY } from "./setup-form";
import { useEffect, useState } from "react";
import { LumiPanel, type HostCommand, type NoteEvent, type PanelHost, type ProgressEvent, type Quote, type StoredMessage, type TurnAnswer } from "lumi";
import { answerInWords, debugText, inWords, keepTechnical, switchDebug } from "./errors";
import { keepKeyboardInField } from "./keyboard";

/** Subscribes to a Tauri event for the panel; the returned function unsubscribes, also when called before `listen` resolves. */
function subscribe<T>(name: string, listener: (payload: T) => void): () => void {
  let off: (() => void) | undefined;
  let closed = false;
  void listen<T>(name, (ev) => listener(ev.payload)).then((unlisten) => {
    if (closed) unlisten();
    else off = unlisten;
  });
  return () => {
    closed = true;
    off?.();
  };
}

let debugOn = false;
let note: ((event: NoteEvent) => void) | undefined;
let handed: ((given: Quote | File) => void) | undefined;

/** Shows what `/debug` has to say, the technical text of the last error among it, while `/debug` is on; takes it away when it is off (`errors.ts`). */
function showLast() {
  const text = debugText();
  if (text === null) note?.({ kind: "remove", id: "technical-text" });
  else note?.({ kind: "show", note: { id: "technical-text", text, mark: "shown because /debug is on; nothing was sent" } });
}

const host: PanelHost = {
  // `/setup` (spec/13 R-13.31): the card that takes the platform key (`setup-form.tsx`).
  openSetup: () => openPlatformSetup(),
  send: async (text, image, quote) => {
    if (debugOn) console.debug("[Lumi debug] turn started", { characters: text.length });
    const answer = await invoke<TurnAnswer>("lumi_send", { text, image: image ?? null, quote: quote ?? null });
    if (debugOn) console.debug("[Lumi debug] turn ended", answer.kind === "failure" ? { kind: answer.kind, code: answer.code } : { kind: answer.kind });
    return withSourceWords(answer);
  },
  // What the person marked in a page and sent with its right click (`src-tauri/src/page_menu.rs`, `quote.rs`): a card over the question box.
  // An image dropped on the panel comes the same way (`drop.ts`).
  onHanded: (listener) => {
    handed = listener;
    const off = subscribe<Quote>("page-quote", listener);
    return () => {
      if (handed === listener) handed = undefined;
      off();
    };
  },
  openSource: (id) => invoke("source_open", { id }),
  // What an `@` offers: the applications (`mentions.ts`).
  mentions: async () => appMentions(await invoke<NamedApp[]>("app_list")),
  // The image that goes with one message, kept in memory until it is sent (`src-tauri/src/images.rs`).
  attachments,
  // Speaking a message: its words go to the message box, and nothing is sent as a message (`src-tauri/src/voice.rs`).
  voice,
  // What Lumi proposes to change, approved with the PIN or declined (`src-tauri/src/approvals.rs`).
  approvals: hostApprovals(subscribe),
  // What each of Lumi's agents does now and what it did, in a section of the panel that stays open (`src-tauri/src/team_live.rs`).
  ...agentHost(subscribe),
  // Whether the platform credential and the inference route are in place, from the Rust side (`lumi_platform_status`: no value, only states). With one
  // missing the panel shows its "the platform credential is missing" / "the route is missing" notice, and a turn answers the library's failure code.
  status: async () => {
    const s = await invoke<{ credential: "present" | "absent" | "unreadable"; adopted_from: string | null; route: string | null }>("lumi_platform_status");
    return { credential: s.credential === "present", route: s.route !== null };
  },
  onProgress: (listener) => subscribe<ProgressEvent>("lumi-progress", (event) => {
    if (debugOn) console.debug("[Lumi debug] progress", event);
    listener(event);
  }),
  // The app's own notes (PROPOSED, spec/26 section 22.5, flag q-26-26, turned on below): a domain in quarantine, or a configuration file with
  // something wrong in it, is said here without being asked.
  // The shell adds one more: the first time the window was closed to the tray.
  onNote: (listener) => {
    note = listener;
    // An error the bar told in words: its technical text comes here, where `/debug` is (`bar.ts`).
    const offTechnical = subscribe<string>("technical-text", (text) => {
      keepTechnical(text);
      showLast();
    });
    const offRuntimes = runtimeNotes(listener);
    const offWorking = workingNotes(listener);
    const offShell = shellNotes(listener);
    // What the shell read of a page as it loaded (`src-tauri/src/page_context.rs`): counts only; `/seen` lists the rows.
    const offPage = subscribe<{ application: string; pack: string; output: string; rows: number; seen: number; hidden: number }>("page-context", (read) => {
      const what = read.output === "jobs.listing" ? "job postings" : "items";
      const more = read.seen > read.rows ? ` (${read.seen} on the page)` : "";
      listener({ kind: "show", note: { id: "page-context", text: `Lumi sees ${read.rows} ${what} on this page${more}. /seen lists them.`, mark: "read by Casement from the page; nothing was sent" } });
    });
    // The import of the person's mail (`src-tauri/src/mail.rs`): how far it is, then what it kept.
    const offMail = subscribe<{ text: string; done: boolean }>("mail-import", (read) => {
      listener({ kind: "show", note: { id: "mail-import", text: read.text, mark: "read on this computer; nothing was sent" } });
    });
    // What a page downloads (`src-tauri/src/downloads.rs`): that it began, then where the file is or that there is none.
    const offDownload = subscribe<{ text: string }>("page-download", (read) => {
      listener({ kind: "show", note: { id: "page-download", text: read.text, mark: "said by Casement about a file a page downloaded; nothing was sent" } });
    });
    // The export of the ChatGPT history (`src-tauri/src/chatgpt_export.rs`): how far it is, then what it kept.
    const offChatgpt = subscribe<{ text: string }>("chatgpt-export", (read) => {
      listener({ kind: "show", note: { id: "chatgpt-export", text: read.text, mark: "read from your ChatGPT tab and kept on this computer; nothing was sent" } });
    });
    // A consult between Lumi and ChatGPT (`src-tauri/src/chatgpt_consult.rs`): each round, then the consensus or its absence.
    const offConsult = subscribe<{ text: string }>("consult", (read) => {
      listener({ kind: "show", note: { id: "consult", text: read.text, mark: "your question and Lumi's objections were sent to a ChatGPT temporary chat; the exchange is kept on this computer" } });
    });
    // A refine run in a ChatGPT project (`src-tauri/src/refine.rs`): sent, answered or why it stopped.
    const offRefine = subscribe<{ text: string }>("refine", (read) => {
      listener({ kind: "show", note: { id: "refine", text: read.text, mark: "from /refine, which works in a chat of a ChatGPT project; this note says what was sent and what was kept" } });
    });
    // Another Lumi asking to pair (`src-tauri/src/peers_host.rs`): its logo, its name, what it can do, accept or refuse.
    const offPair = subscribe<{ done?: boolean; text?: string; name?: string; image?: string | null }>("peer-pair", (ask) => {
      if (ask.done) listener({ kind: "remove", id: "peer-pair" });
      else listener({ kind: "show", note: { id: "peer-pair", text: ask.text ?? "", mark: "a pairing request from another Lumi on this computer; nothing was sent", ...(ask.image ? { image: { src: ask.image, alt: `${ask.name ?? "The other application"}'s logo` } } : {}) } });
    });
    // The companion page (`src-tauri/src/companion/`): the note that carries the pairing picture (a QR code of the address and the one-time code) and the
    // notes of what a phone sent. Both are the panel's own note events; the code is only in the picture and never in a note's words.
    const offCompanionQr = subscribe<NoteEvent>("companion-qr", listener);
    const offCompanionNote = subscribe<NoteEvent>("companion-note", listener);
    // A line handed in with `casement --lumi` (`src/agent.ts`, BACKLOG B-90): run here, shown with its answer.
    const offAgent = agentLines(host, listener);
    // What the application ran by itself (`src/jobs.ts`, `src-tauri/src/app_state.rs`): each job that ends, and the ones that ended while the panel was away.
    const offJobs = jobNotes(listener);
    // A file dropped on the panel (`src/drop.ts`): a recording starts `/kb video`, minutes or a transcript `/kb add file`, an image goes beside the question.
    const offDrop = dropNotes(listener, (image) => handed?.(image));
    // The right click of a page (`src-tauri/src/page_menu.rs`): a tool that could not do its part says so.
    const pageMenu = (text: string) => listener({ kind: "show", note: { id: "page-menu", text, mark: hostTexts().pageMenu.mark } });
    const offQuote = subscribe<string>("page-quote-failed", (why) => pageMenu(hostTexts().pageMenu.notHanded(why)));
    const offCopy = subscribe<string>("page-copy-failed", (why) => pageMenu(hostTexts().pageMenu.notCopied(why)));
    // The vault at a sign-in page (`src-tauri/src/vault/fill.rs`): it filled the form, or the page has no login saved and one can be. A host and an entry name, never a value.
    // A bank's page loaded and the vault holds nothing for that bank: the form is offered by itself.
    const offBank = subscribe<Bank>("vault-bank-offer", (bank) => openVaultBank(bank));
    // A session left one field of a page to the person (`/tab ask`, `src-tauri/src/page_value.rs`): the card opens, and closes when the request ends.
    const offAsked = subscribe<ValueAsk>("page-value-asked", (ask) => void openPageValue(ask));
    const offAskEnded = subscribe<{ id: string }>("page-value-ended", ({ id }) => endPageValue(id));
    const offVault = subscribe<{ text: string }>("vault-offer", (said) => {
      listener({ kind: "show", note: { id: "vault-offer", text: said.text, mark: "said by Casement's vault about the page; nothing was read from the form and nothing was sent" } });
    });
    return () => {
      offAgent();
      offJobs();
      offDrop();
      offQuote();
      offCopy();
      offBank();
      offAsked();
      offAskEnded();
      offVault();
      offRuntimes();
      offWorking();
      offShell();
      offPage();
      offMail();
      offDownload();
      offChatgpt();
      offConsult();
      offRefine();
      offPair();
      offCompanionQr();
      offCompanionNote();
      offTechnical();
      note = undefined;
    };
  },
  // `voice` here is the look before 3.0, whose microphone has no action; the 3.0 look reads `voice` above.
  capabilities: { stop: false, capture: false, voice: false },
  // What the person types is read by the application's secret filter before the panel draws, remembers or sends it (R-10.61).
  // The value stays in the application: the panel gets the kinds, and the text with the mark in each value's place.
  secretFilter: {
    read: (text) => invoke<{ id: string; kinds: string[]; store: boolean } | null>("lumi_secret_read", { text }),
    choose: (id, choice) => invoke<string | null>("lumi_secret_choose", { id, choice }),
  },
  // `/debug` logs only turn length, result code and content-free progress metadata; message text and attachments never enter the log.
  setDebug: (on) => {
    debugOn = on;
    console.debug("[Lumi debug] diagnostics", on ? "on" : "off");
  },
  // Session debug is a separate switch: the technical text of the errors, and the desktop hand that `/hand` and `/learn` need.
  debugMode: async (enabled) => {
    const on = await switchDebug(enabled, (wanted) =>
      wanted === undefined ? invoke<boolean>("lumi_debug_status") : invoke<boolean>("lumi_debug_mode", { enabled: wanted }),
    );
    if (enabled !== undefined) showLast();
    return on;
  },
  // Closed, the panel's webview shrinks to the edge tab and the page webview reaches the window's right edge (spec/13 R-13.3).
  setCollapsed: (collapsed) => void invoke("lumi_collapse", { collapsed }),
  // Quick questions (H-196): drawn only while the conversation is empty; a press sends one at once. Casement's own, about what
  // it does (the open page, the applications, the mail and jobs, the vault), in the person's language (the system's).
  quickQuestions: quickQuestions(navigator.language),
  // The stored conversations (`src-tauri/src/conversations.rs`, specs H-194): the panel restores the current one when it opens,
  // lists the saved ones, continues one it opens, and "Nova conversa" makes a new one; none is deleted.
  sessions: {
    current: async () => {
      const now = await invoke<Awaited<ReturnType<NonNullable<PanelHost["sessions"]>["current"]>>>("sessions_current");
      return now && { ...now, messages: now.messages.map(withSourceWords) };
    },
    list: () => invoke("sessions_list"),
    open: async (id) => (await invoke<StoredMessage[]>("sessions_open", { id })).map(withSourceWords),
    create: () => invoke("sessions_create"),
  },
  // The host's own commands (R-13.30). A command typed that is not listed here is answered by the panel as unknown.
  // Each one shows that it is working while it runs (`working.ts`).
  commands: ([
    ...preferencesCommands(),
    {
      name: "learn",
      aliases: [],
      line: "Learn a selected page, save a session recipe and replay it without desktop input while /debug is on.",
      usage: "/learn inspect <selector> | /learn script <JSON> | /learn save <name> <JSON> | /learn recipes | /learn replay <name>",
      kind: "action",
      run: async (args) => {
        if (args.trim().toLowerCase() === "recipes") {
          try { return JSON.stringify(await invoke("lumi_learn_recipes")); }
          catch (error) { return inWords(error); }
        }
        const save = /^save\s+([a-z][a-z0-9_-]{0,39})\s+([\s\S]+)$/i.exec(args.trim());
        if (save) {
          try { return JSON.stringify(await invoke("lumi_learn_save", { name: save[1].toLowerCase(), recipe: save[2] })); }
          catch (error) { return inWords(error); }
        }
        const replay = /^replay\s+([a-z][a-z0-9_-]{0,39})$/i.exec(args.trim());
        if (replay) {
          try { return JSON.stringify(await invoke("lumi_learn_replay", { name: replay[1].toLowerCase() })); }
          catch (error) { return inWords(error); }
        }
        // `/learn type <selector> :: <text>` types into one search field; `/learn search` also sends it.
        const typed = /^(type|search)\s+([\s\S]+?)\s+::\s+(.+)$/i.exec(args.trim());
        if (typed) {
          try { return JSON.stringify(await invoke("lumi_page_type", { selector: typed[2], text: typed[3], send: typed[1].toLowerCase() === "search" })); }
          catch (error) { return inWords(error); }
        }
        const click = /^click\s+([\s\S]+)$/i.exec(args.trim());
        if (click) {
          try {
            const result = await invoke("lumi_page_click", { selector: click[1] });
            return JSON.stringify(result);
          } catch (error) {
            return inWords(error);
          }
        }
        const match = /^(inspect|script)\s+([\s\S]+)$/i.exec(args.trim());
        if (!match) return "Use /learn inspect <selector>, /learn script [{\"op\":\"count\",\"selector\":\"button\"}], /learn save <name> [{\"op\":\"click\",\"selector\":\"button.continue\",\"label\":\"Continue\"}], /learn recipes, or /learn replay <name>. Recipes stay scoped to this tab and exact URL and stop if a button changes. Enable /debug on first.";
        const recipe = match[1].toLowerCase() === "inspect" ? JSON.stringify([{ op: "inspect", selector: match[2] }]) : match[2];
        try {
          const result = await invoke("lumi_learn", { recipe });
          return JSON.stringify(result);
        } catch (error) {
          return inWords(error);
        }
      },
    },
    {
      name: "hand",
      aliases: [],
      line: "Use the desktop hand from this Lumi debug console for a bounded desktop action.",
      usage: "/hand <state|click x y|key combo|type text|scroll x y dx dy|wait milliseconds>",
      kind: "action",
      run: async (args) => {
        const [action = "", ...parts] = args.trim().split(/\s+/);
        let arguments_: Record<string, unknown>;
        if (action === "state" && parts.length === 0) arguments_ = {};
        else if (action === "click" && parts.length === 2 && parts.every((v) => /^-?\d+$/.test(v))) arguments_ = { x: Number(parts[0]), y: Number(parts[1]) };
        else if (action === "key" && parts.length >= 1) arguments_ = { combo: parts.join(" ") };
        else if (action === "type" && parts.length >= 1) arguments_ = { text: args.trim().slice(action.length).trim() };
        else if (action === "scroll" && parts.length === 4 && parts.every((v) => /^-?\d+$/.test(v))) arguments_ = { x: Number(parts[0]), y: Number(parts[1]), dx: Number(parts[2]), dy: Number(parts[3]) };
        else if (action === "wait" && parts.length === 1 && /^\d+$/.test(parts[0])) arguments_ = { milliseconds: Number(parts[0]) };
        else return "Use /hand state, click x y, key combo, type text, scroll x y dx dy, or wait milliseconds. Enable /debug on first.";
        try {
          const result = await invoke("lumi_hand_action", { action, arguments: arguments_ });
          return JSON.stringify(result);
        } catch (error) {
          return inWords(error);
        }
      },
    },
    {
      name: "app",
      aliases: ["application"],
      line: "Opens one of Casement's apps or a known site by name (YouTube, Google, Gmail, LinkedIn, Instagram, X, Facebook, Medium); words after the name open that site's own search for them. Alone, lists the names. close closes one open tab of an app. state says when each app was opened, when it was last signed in and what ran. as opens an app in one of its accounts (/app whatsapp as work); account lists, adds and renames them (/app whatsapp account add Work).",
      usage: "/app | /app <name> [words | address] | /app open <name> [address] | /app <name> as <account> [address] | /app <name> account [list | add <label> | rename <id> <label> | remove <id>] | /app close <name> | /app state [name]",
      kind: "action",
      // The list under the box (R-13.33): the apps and sites whose name starts with what is typed; nothing once a name is followed by words.
      complete: async (typed) => completeApp(typed, await invoke<AppRow[]>("app_list")),
      run: async (args) => {
        const input = args.trim().replace(/\s+/g, " ");
        try {
          // `/app state [name]`: what the database holds about each app (`src-tauri/src/app_state.rs`): opened, last signed in, and its runs.
          const state = /^state(?:\s+(.*))?$/i.exec(input);
          if (state) return await invoke<string>("app_state_run", { args: state[1]?.trim() || null });
          const apps = await invoke<AppRow[]>("app_list");
          if (!input) return `Apps and sites: ${appNames(apps).join(", ")}.
Use /app <name> [words], or /app close <name>.`;
          const close = /^close\s+(.+)$/i.exec(input);
          if (close) {
            const target = pickTarget(close[1], apps);
            if (typeof target === "string") return target;
            await invoke("app_close", { id: target.app });
            return `Closed one open tab of ${target.label}.`;
          }
          // `open` is optional: /app open YouTube and /app YouTube are one request.
          const wanted = input.replace(/^open\s+/i, "");
          // Several accounts of one app (B-111): `/app <name> account …` manages them, `/app <name> as <account> [address]` opens one.
          // Only the first word after the name counts, so a search that holds " as " stays a search.
          const request = parseAccount(wanted, apps);
          if (typeof request === "string") return request;
          if (request?.kind === "manage") return await invoke<string>("accounts_run", { args: request.args });
          if (request?.kind === "open") {
            const { target: there, account } = request;
            await invoke("app_open", there.address ? { id: there.app, address: there.address, account } : { id: there.app, account });
            return there.address
              ? `Opened ${there.label} in account ${account} at ${there.address}.`
              : `Opened ${there.label} in account ${account}.`;
          }
          const target = pickTarget(wanted, apps);
          if (typeof target === "string") return target;
          // One navigation: the address goes with the open (B-jobs-search-reverts), not after it.
          await invoke("app_open", target.address ? { id: target.app, address: target.address } : { id: target.app });
          if (target.words) return `Opened ${target.label}'s search for “${target.words}” at ${target.address}.`;
          return target.address ? `Opened ${target.label} at ${target.address}.` : `Opened ${target.label}.`;
        } catch (error) {
          return inWords(error);
        }
      },
    },
    {
      // B-111 S3 (operator, 2026-12-09: "yo podría bloquear una aplicación para no ser vista"): one PIN, locked accounts closed until unlocked.
      // The PIN is never part of the command: the commands that need it open an inline card whose boxes go straight to the Rust side
      // (`lock-form.tsx`, `src-tauri/src/lock.rs`).
      name: "lock",
      aliases: ["bloquear"],
      line: "Locks an app's account behind a PIN so it cannot be seen or driven until it is unlocked. The page keeps running behind the lock. /lock pin sets the PIN (typed in a card, never in the message); the lock panel in the app's tab unlocks it for as long as you stay on it plus 60 seconds.",
      usage: LOCK_USAGE,
      kind: "action",
      run: async (args) => {
        try {
          const apps = await invoke<AppRow[]>("app_list");
          const request = parseLock(args, apps);
          if (typeof request === "string") return request;
          switch (request.kind) {
            case "list":
              return await invoke<string>("lock_list");
            case "pin":
              openLockForm({ mode: "pin" });
              return "The PIN card is open above the message box: type the PIN there (6 to 12 digits); it goes to Casement only.";
            case "clear":
              openLockForm({ mode: "clear" });
              return "The PIN card is open above the message box: type the current PIN there to remove it. It is refused while an app is locked.";
            case "lock":
              return await invoke<string>("lock_mark", { application: request.app, account: request.account });
            case "off":
            case "unlock":
              openLockForm({ mode: request.kind, application: request.app, label: request.label, account: request.account });
              return `The PIN card is open above the message box: type the PIN there to ${request.kind === "off" ? "take the lock off" : "unlock"} ${request.label}.`;
          }
        } catch (error) {
          return inWords(error);
        }
      },
    },
    {
      // specs lumi/spec/26 section 26.2 (H-202): the period, the card of sources, the sweep, the findings folder.
      name: "action",
      aliases: ["accion", "acao"],
      line: "Sweeps the sources you tick (Gmail, Google Chat, Google Calendar, Jira) over a period, reading only, and writes the findings.",
      usage: "/action last 15 days · last 2 weeks · last week · last month · today · yesterday",
      kind: "action",
      run: async (args) => {
        try {
          const offer = await invoke<Offer>("action_sources", { period: args });
          const ticked = await pickSources(offer);
          if (ticked === null) return "Nothing was swept.";
          return await invoke<string>("action_run", { label: offer.label, from: offer.from, to: offer.to, sources: ticked });
        } catch (error) {
          return inWords(error);
        }
      },
    },
    {
      name: "jira",
      aliases: [],
      line: "Works with Jira and Atlassian Rovo through the Jira page and its DOM; the Rovo browser extension is isolated to the Jira profile.",
      usage: "/jira import <PROJECT> <folder> · /jira record <KEY>… <folder> · /jira rovo status | discover | fetch | install | enable <confirmation> | open | disable | remove",
      kind: "action",
      run: async (args) => {
        try {
          if (/^rovo(?:\s|$)/i.test(args.trim())) return await invoke<string>("jira_rovo", { args });
          return await invoke<string>("jira_run", { args });
        }
        catch (error) { return inWords(error); }
      },
    },
    // The calibration lab (B-140): a loopback web server with test pages that report what they received; started and stopped
    // from here, never at launch. Ported from the Lumi specification's browser-host example.
    {
      name: "calibrate",
      aliases: ["lab"],
      line: "Starts the calibration lab on this machine: test pages with buttons, forms and captchas that report what they received.",
      usage: "/calibrate [on|off|status]",
      kind: "action",
      run: async (args) => {
        const word = args.trim().toLowerCase() || "on";
        if (word === "off") {
          await invoke("calibrate_stop");
          return "Calibration lab stopped.";
        }
        if (word === "status") {
          const s = await invoke<{ running: boolean; url: string | null; requests: number }>("calibrate_status");
          return s.running ? `Calibration lab running at ${s.url}; ${s.requests} requests answered.` : "Calibration lab is not running.";
        }
        if (word !== "on") return "Use /calibrate on, /calibrate off or /calibrate status.";
        const { url } = await invoke<{ url: string }>("calibrate_start", {});
        await invoke("app_open", { id: "browser", address: url });
        return `Calibration lab running at ${url}; its index is open in a Browser tab.`;
      },
    },
    {
      name: "kb",
      aliases: [],
      line: "The knowledge base: keeps the page open in a tab or a file of meeting minutes or a transcript (.txt, .md, .docx, .vtt, .srt), keeps the issues of the signed-in Jira site (`/kb sync jira`), answers what the kept pages, the Jira issues and the kept mail say about a topic (each line with its source and a reference), lists the kept pages, and makes the knowledge base of a video on the platform (transcript, statements, frames) kept on this computer, from a YouTube address or from a recording on this computer (.mp4, .mkv, .webm, .mov, .m4a, .mp3, .wav), which is sent as it is and never moved or removed.",
      usage: "/kb add [@<app>[:<account>]] [#tag ...] · /kb add file <path> [#tag ...] · /kb about <words> [#tag ...] [@source] · /kb list [#tag ...] [@source] · /kb sync calendar [days-back] [days-ahead] · /kb sync jira [days-back] · /kb sync chat [days-back] · /kb video <YouTube address | \"recording path\"> [language] · /kb status [video id]",
      kind: "action",
      run: async (args) => {
        // `/kb add|about|list|sync` are `src-tauri/src/knowledge.rs`; `/kb video` and `/kb status` stay in `video_kb.rs`.
        const verb = (args.trim().split(/\s+/)[0] ?? "").toLocaleLowerCase();
        const command = verb === "add" || verb === "about" || verb === "list" || verb === "sync" ? "kb_knowledge" : "kb_run";
        try { return await invoke<string>(command, { args }); }
        catch (error) { return inWords(error); }
      },
    },
    {
      name: "tab",
      aliases: [],
      line: "Says the address the active tab's page is on now, read from the page itself.",
      usage: "/tab new [address] | close <number> | list | rest [on|off|<minutes> [<minutes>]] | url | text [<number>|@<app>] [from <character>] | look | dom [@<app>] | images [@<app>] [#tag ...] | find <text> | run [@<app>|@<number>] <javascript> | ask [@<app>|@<number>] password|code <css selector> | file [@<app>] <path> | downloads [[@<app>] to <folder>|default] | reload [@<app>|@<number>] | allow camera|microphone",
      kind: "action",
      run: async (args) => {
        const [first, ...rest] = args.trim().split(/\s+/);
        const verb = (first ?? "").toLocaleLowerCase();
        const text = rest.join(" ");
        // the line as typed, its spaces and line breaks kept
        const line = args.trim().slice((first ?? "").length).trim();
        // `/tab new`: a new tab at Home, selected; the tabs that were open keep their pages (BUGS B-app-open-replaces-the-selected-tab).
        // `/tab new <address>`: that address in a new Browser tab. The answer does not repeat it: an address can carry a token.
        if (verb === "new") {
          try {
            const number = await invoke<number>("tab_new", { address: text || null, byLine: true });
            return text ? `Opened the address in a new Browser tab, number ${number}. /tab list says where it is, and /tab close ${number} closes it.` : `Opened a new tab, number ${number}.`;
          }
          catch (error) { return inWords(error); }
        }
        // `/tab close <number>`: closes a tab that `/tab new` opened, never one of the person's (`tab_end` in `src-tauri/src/tabs.rs`).
        if (verb === "close") {
          try { return await invoke<string>("tab_end", { args: line }); }
          catch (error) { return inWords(error); }
        }
        // `/tab ask [@<app>|@<number>] password|code <selector>`: the person writes that one field's value in a card (`src-tauri/src/page_value.rs`).
        if (verb === "ask") {
          try { return await invoke<string>("tab_ask", { args: line }); }
          catch (error) { return inWords(error); }
        }
        // `/tab allow camera|microphone`: the Browser lets the site of its tab use that device (`src-tauri/src/tabs.rs`, `tab_allow`).
        if (verb === "allow" && text) {
          try { return await invoke<string>("tab_allow", { media: text }); }
          catch (error) { return inWords(error); }
        }
        // `/tab file [@<app>] <path>`: a file of this computer given to the page's file input (`src-tauri/src/page_file.rs`).
        // `/tab downloads [[@<app>] to <folder>|default]`: what the pages downloaded, and where a tab's files go (`src-tauri/src/downloads.rs`).
        if (verb === "downloads") {
          try { return await invoke<string>("tab_downloads", { args: line }); }
          catch (error) { return inWords(error); }
        }
        // `/tab list` and `/tab text [<number>|@<app>] [from <character>]`: the open tabs, and the text one shows, selecting nothing.
        if (verb === "list" || verb === "text") {
          try { return await (verb === "list" ? invoke<string>("tab_list") : invoke<string>("tab_text", { args: line })); }
          catch (error) { return inWords(error); }
        }
        // `/tab rest [on|off|<minutes> [<minutes>]]`: when unused tabs sleep and when their page is closed (`src-tauri/src/rest.rs`).
        if (verb === "rest") {
          try { return await invoke<string>("tab_rest", { args: line }); }
          catch (error) { return inWords(error); }
        }
        // `/tab reload [@<app>]`: the engine loads the page again, a hung one too (`tab_reload` in `src-tauri/src/tabs.rs`).
        if (verb === "reload") {
          try { return await invoke<string>("tab_reload", { target: text }); }
          catch (error) { return inWords(error); }
        }
        if (verb === "file" && text) {
          try { return await invoke<string>("tab_file", { args: line }); }
          catch (error) { return inWords(error); }
        }
        if (!(verb === "url" || verb === "look" || verb === "dom" || verb === "images" || ((verb === "find" || verb === "run") && text))) return "Use /tab list (the open tabs, their numbers and whether each is awake, asleep or its page closed; @<number> names one wherever @<app> does), /tab close <number> (closes a tab /tab new opened), /tab ask password|code <css selector> (the person writes the value of that field in Casement, and it is never answered), /tab rest (when unused tabs sleep and close their page), /tab text [<number>|@<app>] [from <character>] (the text a page shows, in pieces), /tab url, /tab look (what the page measures over three seconds, with two screenshots), /tab find <text> (where the page keeps a control with that text), /tab dom [@<app>] (keeps the whole DOM of the page, without script text, field values, typed text in editable areas or values of attributes with secret-looking names, as a compressed file and says where it is), /tab images [@<app>] [#tag ...] (walks the live page and keeps each image of 256 px or more on a side as its own file at its original size, with a row and tags in the database; see /images), or /tab run [@<app>] <javascript> (runs the line in the active tab's page and says its value, or with @<app>, as in /tab run @instagram document.title, in that application's tab without selecting it; print counts and booleans, never a field's value or a token). Also /tab file [@<app>] <path> (gives a file of this computer to the page's file input; nothing is sent), /tab downloads (what the pages downloaded), /tab downloads [@<app>] to <folder> (the files of that tab go there, several in a row too; to default ends it), /tab reload [@<app>] (the engine loads the page again, a hung one too), /tab new (a new tab at Home) and /tab allow camera|microphone (the Browser lets the site of its tab use that device).";
        try {
          if (verb === "run") return await invoke<string>("tab_run", { expression: line });
          if (verb === "dom") return await invoke<string>("tab_dom", { target: line });
          // `/tab images [@<app>] [#tag ...]`: the images of the live page, each its own file (`src-tauri/src/page_images.rs`).
          if (verb === "images") return await invoke<string>("tab_images", { args: line });
          return await (verb === "url" ? invoke<string>("tab_url") : invoke<string>("tab_look", { findText: verb === "find" ? text : null }));
        } catch (error) {
          return inWords(error);
        }
      },
    },
    {
      name: "images",
      aliases: [],
      line: "Lists the images /tab images kept from pages, newest first, by tag or application, says where one's file is, and adds tags to one.",
      usage: "/images [#tag ...] [@<app>] | /images file <hash-prefix> | /images tag <hash-prefix> #tag [#tag ...]",
      kind: "action",
      run: async (args) => {
        try { return await invoke<string>("images_run", { args }); }
        catch (error) { return inWords(error); }
      },
    },
    {
      name: "chatgpt",
      aliases: [],
      line: "Keeps your whole ChatGPT history (every conversation and project) in the chatgpt folder of Casement's data folder, read through the ChatGPT tab. save keeps one chat, the one shown or the one at an address, as a markdown file. open shows a project, or a chat of it, by name: use it when the person asks to open or enter a chat of a ChatGPT project.",
      usage: "/chatgpt export | save [address of a chat] | open <project> [<chat>]",
      kind: "action",
      run: async (args) => {
        try { return await invoke<string>("chatgpt_run", { args }); }
        catch (error) { return inWords(error); }
      },
    },
    {
      name: "update",
      aliases: [],
      line: "Asks GitHub for a newer Casement and, on an installed copy, installs it and restarts; a portable copy only says where the newer zip is.",
      usage: "/update [check | install]",
      kind: "action",
      run: async (args) => {
        try { return await invoke<string>("update_run", { args: args.trim() }); }
        catch (error) { return inWords(error); }
      },
    },
    {
      name: "companion",
      aliases: [],
      line: "The companion page: a phone on this local network pairs with a QR code, chats with Lumi and can keep a site login in the vault. `values on` lets it answer what a page waits for (/tab ask) too.",
      usage: "/companion [on | off | status | values [on | off]]",
      kind: "action",
      run: async (args) => {
        try { return await invoke<string>("companion_run", { args: args.trim() || null }); }
        catch (error) { return inWords(error); }
      },
    },
    {
      name: "consult",
      aliases: ["consulta"],
      line: "Co-authoring: your question goes to a ChatGPT temporary chat, Lumi checks each answer, and they go back and forth (3 rounds at most) until they agree.",
      usage: "/consult <pregunta>",
      kind: "action",
      run: async (args) => {
        try { return await invoke<string>("consult_run", { args }); }
        catch (error) { return inWords(error); }
      },
    },
    {
      name: "refine",
      aliases: ["refinar"],
      line: "Refining a design: your seed (text or a file) goes with the saved prompt as one first message to a new chat of a ChatGPT project, and the answer is kept; `say <tag>` sends one more message in that chat and keeps its answer; `deliver [<tag>]` asks that chat for the final file and keeps it.",
      usage: "/refine [project=<name>] [attach=<file or folder>] <text> | /refine [project=<name>] [attach=<file or folder>] file <path> | /refine [project=<name>] story <KEY> | /refine status [<tag>] | /refine [attach=<file or folder>] say <tag> <text> | /refine [attach=<file or folder>] say <tag> file <path> | /refine deliver [<tag>] [again]",
      kind: "action",
      run: async (args) => {
        try { return await invoke<string>("refine_run", { args }); }
        catch (error) { return inWords(error); }
      },
    },
    {
      name: "control",
      aliases: ["controle", "habilitado"],
      line: "What is enabled and why: the Google APIs, mail through the API, the mail backfill, the Takeout file, mail notification, Slack and Teams, each with its reason and the capability it is missing.",
      usage: "/control [status]",
      kind: "action",
      run: async (args) => {
        try { return await invoke<string>("control_run", { args }); }
        catch (error) { return inWords(error); }
      },
    },
    {
      name: "chat2chat",
      aliases: ["chatgpt-send"],
      line: "From Lumi, sends the exact message you provide to the active ChatGPT app and returns its reply as untrusted page text.",
      usage: "/chat2chat <message|inspect>",
      kind: "action",
      run: async (args) => {
        if (!args.trim()) return "Use /chat2chat <message> to send exactly that message to the active ChatGPT app, or /chat2chat inspect to inspect visible input-control attributes without sending a message.";
        try { return await invoke<string>("chatgpt_chat2chat", { message: args }); }
        catch (error) { return inWords(error); }
      },
    },
    {
      name: "platform",
      aliases: ["plataforma"],
      line: "Shows the features, routes, model modalities and decision status enabled for this platform credential.",
      usage: "/platform",
      kind: "action",
      run: async (args) => {
        try { return await invoke<string>("platform_run", { args }); }
        catch (error) {
          const told = inWords(error);
          if (debugOn) return told;
          return "No pude iniciar la consulta del estado de plataforma. Reinicia Casement y vuelve a intentarlo; si continúa, comparte este mensaje con soporte.";
        }
      },
    },
    // The page log (`src-tauri/src/devtools.rs`): what each page's console says, its exceptions and the browser's log, kept on this machine.
    {
      name: "pagelog",
      aliases: ["console"],
      line: "Shows what the open pages wrote to their console, their errors and failed loads; turns the page log on or off.",
      usage: "/pagelog [on|off|errors|<count>]",
      kind: "action",
      run: async (args) => {
        try { return await invoke<string>("pagelog_run", { args }); }
        catch (error) { return inWords(error); }
      },
    },
    // The calls every page makes, with their answers (`src-tauri/src/calls.rs`): always kept, with no switch; no model reads them.
    {
      name: "calls",
      aliases: ["llamadas"],
      line: "Shows the web calls the open applications made and what each answered, always kept on this machine: the count per application, the last ones of one, one with its answer or one place of that answer (a place is written as /calls find gives it, such as $.items[0].name), or the ones whose answer holds a text.",
      usage: "/calls [app] | /calls show <number> [place] | /calls find <text>",
      kind: "action",
      run: async (args) => {
        try { return await invoke<string>("calls_run", { args }); }
        catch (error) { return inWords(error); }
      },
    },
    // `/window show` (`src-tauri/src/shell.rs`, `window_run`): a minimized window hides its pages, and a hidden page draws no list.
    {
      name: "window",
      aliases: ["ventana"],
      line: "Restores the application's window from the taskbar and brings it to the front, so the pages draw again.",
      usage: "/window show",
      kind: "action",
      run: async (args) => {
        try { return await invoke<string>("window_run", { args }); }
        catch (error) { return inWords(error); }
      },
    },
    // `/schedule` (`src-tauri/src/schedule.rs`): the jobs the application runs by itself are rows of the database; this lists them and
    // changes them. Only commands that never post, send, delete or sign in can be scheduled; the Rust side holds that list.
    {
      name: "schedule",
      aliases: ["schedules"],
      line: "Lists the jobs the application runs by itself (what runs, how often, on or off, its last run and result, when it is due next) and adds, turns on or off, and removes them.",
      usage: SCHEDULE_USAGE,
      kind: "action",
      run: async (args) => {
        const request = parseSchedule(args);
        if (typeof request === "string") return request;
        try {
          return await invoke<string>("schedule_run", { ...request });
        } catch (error) {
          return inWords(error);
        }
      },
    },
    // `/team` (`src-tauri/src/team.rs`): Lumi's agents. `/agents` was already a name of `/links` and keeps meaning that.
    {
      name: "team",
      aliases: ["equipo", "agentes"],
      line: "Lists Lumi's agents: what each one does, whether it is working, idle or archived, and its jobs with their last run. Makes one of your own, archives one so that it does nothing at all, brings it back, and deletes one you made.",
      usage: "/team [list] | /team create <name> for <word>[, <word>...] [with <agent>[, <agent>...]]: <instruction> | /team archive <agent> [why] | /team enable <agent> [why] | /team delete <name>",
      kind: "action",
      run: async (args) => {
        try { return await invoke<string>("team_run", { args }); }
        catch (error) { return inWords(error); }
      },
    },
    // `/diagnose` (`src-tauri/src/diagnose.rs`, BACKLOG B-104, B-105): Casement records a page's console, exceptions, navigations and
    // failed requests, or an extension worker's console, through the engine's developer protocol, with no developer tools window.
    // `act` runs here because the command it wraps is a Lumi command: begin the recording (armed: every tab the command opens joins it
    // at its creation, and the command's extension worker, for `/jira rovo ...`), run it, end the recording.
    {
      name: "diagnose",
      aliases: ["diagnosis"],
      line: "Records what a page (or an extension's background worker) says for a few seconds, console, errors, navigations and failed requests, and answers what it saw. act runs another command inside the recording.",
      usage: `/diagnose [@<app>[:<account>]] [seconds] | ${DIAGNOSE_ACT_USAGE} | /diagnose worker <extension id | name> [seconds] [@<app>] | /diagnose targets [@<app>] | /diagnose last | /diagnose show <id>`,
      kind: "action",
      run: async (args) => {
        const clean = (error: unknown) => inWords(error);
        const act = /^act(?:\s+(.*))?$/is.exec(args.trim());
        if (!act) {
          try { return await invoke<string>("diagnose_run", { args }); }
          catch (error) { return clean(error); }
        }
        const parsed = parseAct(act[1] ?? "");
        if (typeof parsed === "string") return `Use ${parsed}`;
        const [name, rest] = splitCommand(parsed.command);
        if (name === "diagnose" || name === "diagnosis") return "A diagnosis does not run another diagnosis.";
        const inner = host.commands?.find((c) => c.name === name || c.aliases.includes(name));
        if (!inner) return `Unknown command: /${name}.`;
        let handle: number;
        try { handle = await invoke<number>("diagnose_begin", { target: parsed.target, seconds: parsed.seconds, command: parsed.command }); }
        catch (error) { return clean(error); }
        let answer = "";
        try { answer = String((await inner.run(rest)) ?? ""); }
        catch (error) { answer = `The command failed: ${clean(error)}`; }
        try {
          const summary = await invoke<string>("diagnose_end", { handle, command: parsed.command });
          return `${parsed.command} answered: ${answer.slice(0, 300) || "(nothing)"}\n\n${summary}`;
        } catch (error) { return clean(error); }
      },
    },
    // The saved conversations (`src-tauri/src/conversations.rs`, Lumi `08` R-08.7 to R-08.9, specs H-194): they survive a restart.
    {
      name: "conversations",
      aliases: ["historial", "conversas"],
      line: "The saved conversations, newest first, kept on this computer across restarts: reopen one and continue it, or start a new one without deleting any.",
      usage: "/conversations [open <n> | new]",
      kind: "action",
      run: async (args) => {
        try { return await invoke<string>("conversations_run", { args: args.trim() || null }); }
        catch (error) { return inWords(error); }
      },
    },
    // The vault (spec/26 R-13.38, R-10.64; specs H-193): its entries by name, group, type and date, never a value. The app runs it in every state of Lumi.
    {
      name: "vault",
      aliases: ["cofre"],
      line: "Opens the vault: its entries by name, group, type and date, never a value; find one, add or replace a value in its own form, make one with made-up values for the person to complete (`draft`), or delete one; `import <source>` copies the entries of a source listed in transfers.json, and `import <path-to-folder>` those of a password-keyed credential store in that folder, into this vault.",
      usage: "/vault [find <words> | add <entry> [field] | draft <site> [<field> ...] | replace <n> [field] | rename <n> <site> | remove <n> [confirm] | import <source | path-to-folder> | from-chat [confirm]]",
      kind: "action",
      run: async (args) => {
        // `import <source>` (a row of the transfer table) or `import <path-to-folder>` (a password-keyed store, `vault/donor/dpapi_vault.rs`):
        // copies that source's entries into its group, once (a marker stops a second copy). The answer is counts and the group name,
        // never a title or a value.
        const bring = /^import\s+(.+)$/i.exec(args.trim());
        if (bring) {
          const typed = bring[1].trim();
          const source = /^[a-z]:[\\/]|^\\\\/i.test(typed) ? typed : typed.toLocaleLowerCase();
          try {
            const r = await invoke<{ source: string; outcome: string; entries: number; detail: string | null }>("ready_vault_transfer_run", { name: source });
            const group = `\`${r.source}\``;
            if (r.outcome === "imported") return `${source}: ${r.entries} brought into the group ${group}, 0 already there, 0 failed.`;
            if (r.outcome === "already") return `${source}: 0 brought, ${r.entries} already there (group ${group}), 0 failed.`;
            if (r.outcome === "no-donor") return `${source}: not found on this computer, 0 brought, 0 already there, 0 failed${r.detail ? ` (${r.detail})` : ""}.`;
            if (r.outcome === "needs-hello") return `${source}: 0 brought, 0 already there, 0 failed; its vault opens with Windows Hello, which this command does not ask.`;
            return `${source}: 0 brought, 0 already there, 1 failed${r.detail ? ` (${r.detail})` : ""}.`;
          } catch (error) { return inWords(error); }
        }
        // `add`, or `add <page>` with no field: the form inside the panel, page, user name and password in one step (B-vault-form-in-lumi).
        const login = /^add(?:\s+(?:site:)?(\S+))?$/i.exec(args.trim());
        // `add <bank>`: a banking application takes its own form (agency, account, password digits, verification key).
        const named = /^add\s+(.+)$/i.exec(args.trim());
        if (named) {
          const want = named[1].trim().toLocaleLowerCase();
          const apps = await invoke<{ id: string; name: string; category: string }[]>("app_list").catch(() => []);
          const bank = apps.find((a) => a.category === "banking" && (a.id === want || a.name.toLocaleLowerCase() === want));
          if (bank) {
            openVaultBank({ id: bank.id, name: bank.name });
            return `The vault form for ${bank.name} is open above the message box: agency, account, password digits and verification key; the values go to the vault only.`;
          }
        }
        if (login) {
          openVaultLogin(login[1] ?? "");
          return "The vault form is open above the message box: page, user name and password; the values go to the vault only.";
        }
        try { return await invoke<string>("vault_run", { args: args.trim() || null }); }
        catch (error) { return inWords(error); }
      },
    },
    {
      name: "teams",
      aliases: [],
      line: "Reads the chats Teams shows, or the messages of one chat, into a JSON file. It writes nothing in Teams and leaves a chat with unread messages closed.",
      usage: "/teams chats @teams [to <folder>] | /teams messages @teams <id or \"exact name\"> [--since <date>] [--until <date>] [--open-unread] [to <folder>]",
      kind: "action",
      run: async (args) => {
        try { return await invoke<string>("teams_run", { args }); }
        catch (error) { return inWords(error); }
      },
    },
    {
      name: "mail",
      aliases: ["correo"],
      line: "Reads your exported mail (Google Takeout .mbox) into database.sqlite in Casement's data folder, searches it by words and by meaning, and lists the employment mail.",
      usage: "/mail [page [p<N>] <Gmail query, read in the signed-in Gmail app> | page check <Gmail query, the page against the Gmail API> | status [cached or Gmail query] | sync [all, resume or Gmail query] | list @outlook [--query \"<search>\"] [--since <date>] [--until <date>] [to <folder>] | inventory [--since <date>] [--until <date>] [to <folder>], the domains that write to you and the ones the mail links to | save @outlook <words of the subject> [--at <time shown>] [--query \"<search>\"] [#<n>] [to <folder>] | save @outlook --since <date> [--until <date>] [--query \"<search>\"] [--unread] [to <folder>], the mails of those days as files with an index | import [--all] <file.mbox> | search <words> | search [--from <address, domain or name>] [--since <date>] [--until <date>] [\"<words>\"] [to <folder>], all the kept mail of a sender or of some days | attachments [message id or row] | source [message id, row or hash start | verify] | meaning | recruiters | jobs [n] | <class> [n]]",
      kind: "action",
      run: async (args) => {
        try { return await invoke<string>("mail_run", { args }); }
        catch (error) { return inWords(error); }
      },
    },
    {
      name: "google",
      aliases: [],
      line: "Your own Google account: the OAuth client you pick is sealed in the vault, the consent runs in the system browser, and Gmail is read only. Ask Lumi for messages in ordinary language; you do not need Gmail search operators. Use this action to check or set up the connection.",
      usage: "/google [estado | cliente | conectar]",
      kind: "action",
      run: async (args) => {
        try { return await invoke<string>("google_run", { args }); }
        catch (error) { return inWords(error); }
      },
    },
    {
      name: "boletos",
      aliases: [],
      line: "Reads your Gmail (read only) for the last days and writes a report of the boletos and charges addressed to your company, grouped by emitter, to apps\\boletos\\<date>.md in Casement's data folder.",
      usage: "/boletos [dias]",
      kind: "action",
      run: async (args) => {
        try { return await invoke<string>("boletos_run", { args }); }
        catch (error) { return inWords(error); }
      },
    },
    {
      name: "hunter",
      aliases: ["recruiters", "reclutadores"],
      line: "Crosses the mail of the last two years for every person who evaluated you in a hiring process (messages, calendar invitations, your replies, the company's mail, job pages, LinkedIn links, outcome) and writes one profile per person to the recruiters folder of Casement's data folder.",
      usage: "/hunter [web [n] [again] | messages | linkedin]",
      kind: "action",
      run: async (args) => {
        try { return await invoke<string>("hunter_run", { args }); }
        catch (error) { return inWords(error); }
      },
    },
    {
      name: "linkedin",
      aliases: [],
      line: "Reads your LinkedIn conversation list in the LinkedIn tab (nothing is opened or sent) and keeps it in the linkedin folder of Casement's data folder, crossed with the hunter's people.",
      usage: "/linkedin messages | /linkedin messages save [n] [again] | /linkedin messages status",
      kind: "action",
      run: async (args) => {
        try {
          return await invoke<string>("linkedin_run", { args: args.trim() || null });
        } catch (error) { return inWords(error); }
      },
    },
    {
      name: "extension",
      aliases: [],
      line: "Brings official extension packages from the Chrome Web Store and keeps them in the extensions folder of Casement's data folder; nothing is loaded or run.",
      usage: "/extension fetch <id | store address>… | /extension list",
      kind: "action",
      run: async (args) => {
        try {
          return await invoke<string>("extension_run", { args: args.trim() || null });
        } catch (error) { return inWords(error); }
      },
    },
    {
      name: "instagram",
      aliases: [],
      line: "Reads the posts you saved on Instagram in the Instagram tab (nothing is liked, saved or sent) and keeps each one in the instagram\\posts folder of Casement's media folder.",
      usage: "/instagram collect | /instagram accounts [n | <name>] | /instagram meaning | /instagram similar <code | words> | /instagram watch <account> [list] | /instagram verification | /instagram saved [again] | /instagram saved media | /instagram saved status | /instagram saved release [confirm] [n]",
      kind: "action",
      run: async (args) => {
        try {
          return await invoke<string>("instagram_run", { args: args.trim() || null });
        } catch (error) { return inWords(error); }
      },
    },
    {
      // Lumi `13` section 4.4 (H-203, PROPOSED in inovacc-shared/specs#54): `/links` and `/agents` are both canonical
      // names; this panel registers one name with aliases, so `/agents` is listed as an alias.
      name: "links",
      aliases: ["agents", "vinculos", "vínculos"],
      line: "The Lumi instances and agents on this computer linked to this one or that can be: one row per name, whether it is active, and its pairing state (paired, pending, not paired). Inviting one asks it to pair; its person sees the notice and decides.",
      usage: "/links | /links invite <name> | /links remove <name>",
      kind: "action",
      run: async (args) => {
        try {
          return await invoke<string>("links_run", { args: args.trim() || null });
        } catch (error) { return inWords(error); }
      },
    },
    {
      name: "peers",
      aliases: ["l2l", "pares"],
      line: "Lumi to Lumi on this computer: the other Lumi instances running, pairing with one (its person sees your logo and name and accepts or refuses; no code), answering a request that arrives here, revoking a pairing, sending a paired one a message and showing its reply, or asking it for something.",
      usage: "/peers | /peers list | /peers pair <n | name> | /peers accept | /peers refuse | /peers revoke <n | name> | /peers say <peer> <text> | /peers scope <peer> <scope> <days> | /peers received | /peers forget <id> | /peers call <peer> <tool> [json args]",
      kind: "action",
      run: async (args) => {
        try {
          return await invoke<string>("peers_run", { args: args.trim() || null });
        } catch (error) { return inWords(error); }
      },
    },
    {
      name: "outbound",
      aliases: ["collector", "colector"],
      line: "Everything Casement sent to the cloud, kept whole in the outbound folder of Casement's data folder: the last exchanges, or switch the collector on or off.",
      usage: "/outbound [n | on | off]",
      kind: "action",
      run: async (args) => {
        try {
          type Line = { at: string; purpose: string; url: string; status: number | null; failure: string | null; out: number; in: number; images: number; ms: number; folder: string };
          const r = await invoke<{ on: boolean; folder: string; count: number; sent_bytes: number; received_bytes: number; unwritten: number; last: Line[] }>("outbound", { args: args.trim() || null });
          const kb = (n: number) => `${(n / 1024).toFixed(1)} KB`;
          const head = `Collector ${r.on ? "on" : "off"} · ${r.count} exchanges · ${kb(r.sent_bytes)} sent · ${kb(r.received_bytes)} received · ${r.folder}${r.unwritten ? ` · ${r.unwritten} could not be written` : ""}`;
          const rows = r.last.map((l) => `${l.at} · ${l.purpose} · ${l.status ?? l.failure} · ${kb(l.out)} out · ${kb(l.in)} in${l.images ? ` · ${l.images} file(s)` : ""} · ${l.ms} ms · ${l.folder}`);
          return [head, ...rows].join("\n");
        } catch (error) { return inWords(error); }
      },
    },
    {
      name: "consent",
      aliases: ["cookies"],
      line: "The last cookie banners the decision model looked at in your tabs: the site, what it decided and the control pressed.",
      usage: "/consent",
      kind: "action",
      run: async () => {
        try {
          const rows = await invoke<{ at: string; host: string; outcome: string; pressed: string | null }[]>("consent_recent");
          if (!rows.length) return "No cookie banner was decided since Casement started.";
          return rows.map((r) => `${r.at} · ${r.host} · ${r.outcome}${r.pressed ? ` · pressed "${r.pressed}"` : ""}`).join("\n");
        } catch (error) { return inWords(error); }
      },
    },
    {
      name: "seen",
      aliases: ["visto"],
      line: "Shows what Lumi sees of the page in the active tab, as Casement read it when the page loaded.",
      usage: "/seen",
      kind: "action",
      run: async () => {
        try { return await invoke<string>("seen_run"); }
        catch (error) { return inWords(error); }
      },
    },
    {
      name: "devtools",
      aliases: ["inspect"],
      line: "Opens the developer tools of the page in the active tab, or of the panel.",
      usage: "/devtools [panel]",
      kind: "action",
      run: async (args) => {
        try { return await invoke<string>("devtools_open", { args }); }
        catch (error) { return inWords(error); }
      },
    },
    // Light and dark (PROPOSED, spec/13 section 4.4, R-13.46): `/theme system|light|dark` names the value, `/theme` alone answers with the current
    // choice, any other argument answers with the usage. The parsing, the answers and the change are the Rust side's (`src-tauri/src/theme.rs`):
    // it runs no turn and sends nothing. The change is applied directly, with no presentation-preference card (README, "Light and dark").
    {
      name: "theme",
      aliases: ["tema"],
      line: "Shows or sets the theme: system (follows the operating system), light or dark.",
      usage: "/theme [system|light|dark]",
      kind: "action",
      run: (args) => invoke<string>("theme_run", { args }),
    },
    // The site map of the page shown (PROPOSED, spec/26 sections 29.6 and 29.7, flag q-26-65): `/map start` attaches the observer to the page, `/map stop`
    // folds what it saw into the site's map. Parsing, answers and the observer are the Rust side's (`src-tauri/src/map_command.rs`); it runs no turn.
    {
      name: "map",
      aliases: ["mapa"],
      line: "Maps the site of the page shown: starts a look, then stops it to see the views, URL templates and blocks it kept; shows, saves or clears the map and turns its debug trace on or off.",
      usage: "/map [start|stop|open <url>|show|save|clear|debug on|off]",
      kind: "action",
      run: async (args) => {
        try {
          return await invoke<string>("map_run", { args });
        } catch (error) {
          return inWords(error);
        }
      },
    },
    // The full map of an application's site, kept in its folder (apps\<id>\sitemap\): every page its links reach, with its address,
    // its # route, its headings, menus, forms and tables, and a screenshot. It only moves the tab by address and presses nothing
    // (src-tauri/src/site_map/run.rs).
    {
      name: "sitemap",
      aliases: ["mapa-do-site"],
      line: "Maps the whole site of an application's open tab into its folder: each page's address and route, headings, menus, forms, tables and a screenshot.",
      usage: "/sitemap <app> | /sitemap every <hours>|off <app> | /sitemap stop",
      kind: "action",
      run: async (args) => {
        try {
          return await invoke<string>("sitemap_run", { args });
        } catch (error) {
          return inWords(error);
        }
      },
    },
    // The job sources of Brazil (src-tauri/src/job_sources.rs): the catalogue with each source's confidence score, and the map that
    // opens, reads and scores them one after another. The reading is a fixed expression of counts; no model takes part.
    {
      name: "sources",
      aliases: ["fuentes", "fontes"],
      line: "The job sources of Brazil (boards, banks' career portals, the exchange): lists them with a confidence score from 0 to 100, or opens, reads and scores them.",
      usage: "/sources | /sources map [all | <group> | <id>] | /sources stop",
      kind: "action",
      run: async (args) => {
        try { return await invoke<string>("sources_run", { args }); }
        catch (error) { return inWords(error); }
      },
    },
    // A person's file on one matter, kept on B:\casement\dossiers (src-tauri/src/dossier.rs): its mail and WhatsApp chats, read by Lumi.
    {
      name: "dossier",
      aliases: ["expediente"],
      line: "Keeps a matter's mail and WhatsApp chats on Casement's disk: sets its sources and writes it to dossiers\\<name>\\ in Casement's data folder.",
      usage: "/dossier | /dossier sources <name> <json> | /dossier save <name>",
      kind: "action",
      run: async (args) => {
        try {
          return await invoke<string>("dossier_run", { args });
        } catch (error) {
          return inWords(error);
        }
      },
    },
    // The measurement (PROPOSED, spec/26 section 27, H-168): what the last seven days hold, as plain text lines.
    {
      name: "measure",
      aliases: [],
      line: "Shows the measurements of the last seven days: times per kind and phase and outcomes.",
      usage: "/measure",
      kind: "action",
      run: () => measureCommand(),
    },
    // The audit history (`src-tauri/src/history.rs`): the stored episodes of one local day with their steps. It runs no turn and records no step.
    {
      name: "history",
      aliases: ["historico"],
      line: "Shows what Lumi did on one day: each episode and each step, who made it, when it started and ended, and how it ended.",
      usage: "/history [YYYY-MM-DD]",
      kind: "action",
      run: (args) => historyCommand(args),
    },
    // The runtimes (`src-tauri/src/supervisor/mod.rs`): one line per domain with its process, or a start by hand. It runs no turn and records no step.
    {
      name: "runtimes",
      aliases: [],
      line: "Shows each domain's runtime: its state (with the idle time left when nothing holds it), process id, private memory, processor time, memory limit, holders, restarts and last failure; starts one by hand, which ends its quarantine; or stops one by hand. Development only: stress asks a runtime to take memory, to see its limit act.",
      usage: "/runtimes [start <domain> | stop <domain> | stress <domain> <MiB>]",
      kind: "action",
      run: (args) => runtimesCommand(args),
    },
    // Job Search's saved postings (`src-tauri/src/postings.rs`): read through the `jobs` domain's runtime and the shell's broker. It runs no
    // turn and nothing of it is sent to the AI; the read itself is recorded as a step of the audit history.
    {
      name: "postings",
      aliases: [],
      line: "Shows the saved postings of Job Search, newest first: title, company, place, the day it was saved and its link, with the count of all of them. more shows the next page.",
      usage: "/postings [more]",
      kind: "action",
      run: (args) => postingsCommand(args),
    },
    // The domains' tools (`src-tauri/src/tools.rs`): the registry Lumi's catalogue is built from, and one call by hand through the tool's
    // domain runtime. It runs no turn and nothing of it is sent to the AI; the call is recorded as a step of the audit history.
    {
      name: "tools",
      aliases: [],
      line: "Lists the tools the domains offer Lumi, each with its domain and whether it reads or writes; call runs one by hand through its domain's runtime, with no AI, starting that runtime even with no tab open.",
      usage: "/tools [call <name> [json]]",
      kind: "action",
      run: (args) => toolsCommand(args),
    },
    // The packs (`src-tauri/src/pack_host.rs`): the per-site manifests and page scripts compiled into the shell. It runs no turn, evaluates
    // no script and records no step.
    {
      name: "packs",
      aliases: [],
      line: "Lists the packs compiled into Casement: each with its version, its page scripts with the first characters of their hash, and whether it loaded or why it was refused.",
      usage: "/packs",
      kind: "action",
      run: () => packsCommand(),
    },
    // The start with Windows (`src-tauri/src/shell.rs`): off until the person turns it on here; a development build never registers itself.
    {
      name: "startup",
      aliases: [],
      line: "Says whether Casement starts with Windows (with no window, only its tray icon), or turns that on or off.",
      usage: "/startup [on|off|status]",
      kind: "action",
      run: (args) => startupCommand(args),
    },
  ] satisfies HostCommand[]).map(withWorking).map((command) => ({
    ...command,
    run: async (args: string) => {
      const answer = await command.run(args);
      return typeof answer === "string" ? answerInWords(answer) : answer;
    },
  })),
};


// The panel shows the Light or the Dark mode of the person's choice, and follows a change at once (R-13.48).
void startTheme();

/** The panel reads its status once when it mounts; it is mounted again when the setup card stores the key, so Lumi is ready without a restart. */
function Panel() {
  const [round, setRound] = useState(0);
  // The 3.0 look (panel README, "The 3.0 look: q-32-21") is the person's preference `lumi-3`, on until turned off; a change
  // mounts the panel again with it. Nothing is drawn until the preference is read, so the earlier look never shows first.
  const [look3, setLook3] = useState<boolean | null>(null);
  const [locale, setLocale] = useState<"en" | "es" | "pt-BR">("en");
  useEffect(() => {
    const read = () => void invoke<{ lumi_3: boolean; lumi_locale: "en" | "es" | "pt-BR" }>("preferences_get").then((s) => {
      setLook3(s.lumi_3);
      setHostLocale(s.lumi_locale);
      setLocale(s.lumi_locale);
    }, () => setLook3(true));
    const on = () => setRound((r) => r + 1);
    const look = () => {
      read();
      on();
    };
    read();
    window.addEventListener(READY, on);
    window.addEventListener(LOOK_CHANGED, look);
    return () => {
      window.removeEventListener(READY, on);
      window.removeEventListener(LOOK_CHANGED, look);
    };
  }, []);
  if (look3 === null) return null;
  return (
    <>
      <LumiPanel key={round} host={host} flags={{ "q-26-26": true, "q-32-21": look3 }} locale={locale} context={hostTexts().context} toolLabel={toolWords} codeLabel={codeWords} />
      {/* Here and not beside the panel: it is drawn again when the language arrives. */}
      <PlatformSetup />
    </>
  );
}

keepKeyboardInField();
createRoot(document.getElementById("root")!).render(
  <>
    <Panel />
    <VaultLogin />
    <LockForm />
    <PageValue />
    <ActionPicker />
  </>,
);

