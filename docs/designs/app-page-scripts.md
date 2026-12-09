# App page scripts and the application bootstrap
<!-- rev:006 (RFC 3339) 2026-12-09T17:39:42Z -->

*   **Author:** the operator (owner of the decisions); drafted by the Casement session
*   **Date:** 2026-11-27
*   **Status:** draft 3, through EGM. Two Goldfish read draft 1 and one read draft 2; all said not ready. Draft 3 applies
    their findings and narrows the buildable plan to phases 1-3; writing after the card, the run-time application list
    and the bootstrap's capture are named as next designs. No Goldfish has read draft 3; EGM allows one re-reading, used. Values marked
    PROPOSED are the conservative default; "Open decisions" lists each one
*   **Read at:** Casement `feat/cross-mail` 9e5f7f4; the Lumi library at the commit `shared/specs` pins
*   **Source:** the operator, 2026-11-26 and 2026-11-27 (quoted where used); the global rule "Web work starts in the live
    page" (`~/.claude/CLAUDE.md`)

## Overview

Casement keeps every application's own page scripts in that application's folder on the machine. A **page script** is
one JavaScript file Casement runs in a page of that application each time the page finishes loading, to do one job the
page would otherwise need a person for. The first one presses Agilize's "Entrar" once the vault has filled the form.

This document says where the scripts live and what `app.json` records; the contract every script keeps; how a script
is made (proven by hand in the live page first, written second); how it is versioned and rolled back; who may change
one; and how a new application is added from a sentence (the bootstrap).

**Who changes a script.** Only a turn routed to the **web-pages specialist** gets the tools that change one. In the Lumi
library a specialist is not a second model: it is an instruction fragment, with competencies and keywords, that a turn
takes on when `route_specialists` picks it (`shared/specs/lumi/core/rust/turn/src/instruction.rs:272-285, 316, 421-424`).
Lumi is the orchestrator: it routes, and a turn that was not routed to web-pages is never offered a script tool. That
rule is enforced by which tools the turn's model is declared (section "Who may change a script").

## The Problem

*   The operator asked (2026-11-26) for a place, after installation, where the applications are kept, and inside it
    the scripts injected when the page loads; each application with a skeleton saying when it was created, when it
    was consulted and the version of the script that worked; and that Lumi's agent can change and update them.
*   The operator then said (2026-11-27) that the one with access to change them is the agent specialised in web pages,
    and "Lumi es un orquestador".
*   The operator asked (2026-11-27) for a bootstrap: add an application in natural language; Lumi captures it,
    analyses it ("a veces un PWA"), turns it into an application and generates its folder naming the scripts it needs.
*   On 2026-11-26 about an hour of Rust was written for the Agilize sign-in before anyone typed
    `document.querySelector('#kc-login')` into the real page; the same job tried first in the console took one line.
*   Without a written contract every new script decides again how it checks its host, how it avoids pressing twice and
    what it may read, and it runs with the person's signed-in session.

## Goals

*   One layout and one `app.json` schema for every application.
*   One contract every page script keeps, part of it checked mechanically before a write.
*   One way to make a script: the live page first, its proof recorded in `app.json`.
*   Script tools reach a turn only when it is routed to web-pages, and every change waits for the person's yes on a card.
*   A change never loses a version: every version stays on disk and can be brought back.
*   A new application can be added from a sentence, without a new build of Casement.

## Non-Goals

*   Packs (`crates/packs`, `docs/designs/packs-and-page-scripts.md`) stay read-only extractors run on a domain
    runtime's request, under the guard. A page script is not a pack and the guard does not check it.
*   A Browser tab gets no page script: its profile, `web`, belongs to no application (`apps.rs:41`, `tabs.rs:315`).
*   Frames: a page script runs in the top frame only.
*   No sharing of scripts between machines, no store, no signing. Deferred until a second person uses Casement.

## What is built, and what is proposed

| Part | State | Where |
|---|---|---|
| Folder `apps\<id>\`, `app.json`, `scripts\` | built | `src-tauri/src/app_store.rs` |
| Skeleton seeded at start from `SEEDS` (text from `adjust/<id>/`) | built | `app_store.rs:48-58, 86-104`; called at `lib.rs:683-688` |
| Scripts read from disk and run at every finished page load | built | `tabs.rs:339-340`, `app_store.rs:108-125` |
| First script: Agilize sign-in (v1, see "v1 and the contract") | built; observed signing in through the desktop hand 2026-11-26 | `adjust/agilize/sign-in.js` |
| New `app.json` fields, lock, versions, rollback | proposed | phases 1-2 |
| The web-pages specialist, its read tools, the selector | proposed | phase 3 |
| Its write tools (need the card flow) | next design | "Next designs" |
| Bootstrap: run-time application list, capture, create | next design | "Next designs" |

## Technical Plan

### Where the scripts live

```
D:\casement\apps\             app_store::ROOT, Casement's own disk beside the mail (operator, 2026-11-27); moved once at start-up from <app local data>\apps, which is renamed apps.moved-<time>
  <app id>\                   one folder per application that has a seed, a bootstrap or a script
    app.json
    icon.png                  bootstrapped applications only
    scripts\
      <name>.js               the version that runs
      <name>.v<N>.js          version N, kept; never run
```

What is on disk is what runs. The repository's copy is only a seed: a `SEEDS` entry in `src-tauri/src/app_store.rs`
holding the application id, the script's `file`, `version`, `hosts`, `proven`, and its text by `include_str!` from
`adjust/<app id>/<file>`. At start a seed adds a skeleton or a script the machine lacks; it never replaces a script that
is there (open decision 2). Changing `adjust/` alone ships nothing to a machine that already has the script.

### `app.json`

```json
{
  "id": "agilize",
  "name": "Agilize",
  "created": "2026-11-26T23:56:01Z",
  "consulted": "2026-11-27T00:03:10Z",
  "origin": "built-in",
  "scripts": [
    {
      "file": "sign-in.js",
      "state": "proven",
      "job": "press Entrar once the vault has filled the sign-in form",
      "version": 1,
      "hosts": ["sso.agilizecontabilidade.com.br"],
      "proven": "2026-11-26: by hand in the live page's DevTools console ...",
      "changed_by": "seed",
      "previous": []
    }
  ]
}
```

Rust types (`app_store.rs`). Every field added after draft 1 carries `#[serde(default)]`, so an `app.json` written by
9e5f7f4 still loads:

```rust
struct AppFile {
    id: String, name: String, created: String, consulted: Option<String>,
    #[serde(default = "built_in")] origin: String,          // "built-in" | "bootstrap"
    #[serde(default)] site: Option<Site>,                   // bootstrap only, see "Bootstrap"
    scripts: Vec<ScriptEntry>,
}
struct ScriptEntry {
    file: String,
    #[serde(default = "proven_state")] state: String,       // "proven" | "pending"
    #[serde(default)] job: String,
    version: u32,                                           // 0 for a pending entry
    hosts: Vec<String>,
    #[serde(default)] proven: String,                       // empty only when state is "pending"
    #[serde(default = "seed_author")] changed_by: String,   // "seed" | "web-pages" | "session" (a coding session)
    #[serde(default)] previous: Vec<Previous>,
}
struct Previous { version: u32, file: String, proven: String, replaced: String /* RFC 3339 UTC */ }
```

| Field | Meaning |
|---|---|
| `created` | when the skeleton was made; never changed afterwards |
| `consulted` | the last finished page load of the application, whether or not a script could be read |
| `state` | `proven` runs; `pending` is a job named by the bootstrap, with no file, and does not run |
| `job` | one sentence saying what the script does |
| `version` | raised by one on every change, rollback included |
| `hosts` | the exact hosts the script acts on |
| `proven` | when, where and how this version was proven in the live page: commands, answers, capture paths |
| `changed_by` | who wrote this version. The episode is not given to a tool (`tools/src/catalogue.rs:85, 91`; `data.rs:59-77`), so no id is recorded here; the audit history step of the same call carries it |
| `previous` | every earlier version, oldest first; each `file` exists in `scripts\` |

**One writer at a time.** Every read-change-write of an `app.json` (the page load's `consulted`, a write, a rollback,
the seed) holds one process-wide `Mutex` in `app_store`, and writes to `app.json.tmp` then renames it over `app.json`.

**Missing and unparsable are told apart.** `read` returns `Result<Option<AppFile>, ParseError>`: `Ok(None)` for no
file, `Err` for a file that does not parse. Only `seed`, at start, acts on `Err`: it renames the file to
`app.json.bad-<RFC 3339 with : replaced by ->` and logs it, then makes the fresh skeleton, whose seeded scripts (already
on disk) run as before; scripts the bad file listed and no seed knows do not run until it is restored. `scripts_for` on
`Err` logs and runs nothing, and never renames.

**Only proven entries run.** `scripts_for` reads only entries with `state == "proven"`; a pending entry has no file and
is never read.

### The contract of a page script

1.  **One file, one job, one global function** named `casement` + the application id in PascalCase (hyphens removed) +
    the job in PascalCase: `casementAgilizeSignIn`, `casementReclameAquiBanner`. It takes `w` (the window) and the file
    ends by calling it with `window`.
2.  **Host first.** The function's first statement returns `"elsewhere"` unless `w.location.hostname` is one of its
    hosts. Casement runs every script of an application on every page of it; this check keeps the script on its page.
3.  **Safe at every load.** A script that acts (press, submit, navigate) keeps a mark in `sessionStorage` under
    `casement.<job>.<app id>` and does not act again within a stated time (Agilize: 60 s). Too short a time lets a
    refused password loop; too long blocks a legitimate second sign-in (observed 2026-11-26 with 600 s).
4.  **Bounded waiting.** It checks for its state every 500 ms at most a stated number of times, then stops; it stops
    polling once it acted.
5.  **No value out.** It may test whether a field is empty; it never copies, returns, logs or sends a field's value, a
    cookie or a token. The vault fills; the script presses.
6.  **Only the page's own controls.** A press is `click()` on the one enabled control of the job; with zero or several
    it does nothing. No `fetch`, no `XMLHttpRequest`, no form or address of its own making.
7.  **It stops on a refusal**: a visible non-empty error of the page (selectors found in the live page).
8.  **Plain browser JavaScript**: no module, no import, no build step.
9.  **Its answer.** The function returns a code: `"elsewhere"`, `"pressed_recently"`, or `"waiting"` when it started
    waiting for its state. What it then did is seen on the page, not in the answer (the press happens later).

**Checked before a write** (`app_script_write`, phase 4), deliberately incomplete; the rest is the proof in the live page:

| Check | Refusal code |
|---|---|
| the trimmed text ends with `casement[A-Z][A-Za-z0-9]*\(window\);` | `scripts.no_call` |
| the function's first statement contains `location.hostname` and `return "elsewhere"` | `scripts.no_host_check` |
| none of `fetch(`, `XMLHttpRequest`, `import `, `document.cookie`, `localStorage` appears | `scripts.forbidden` |
| every `.value` is preceded by `!` or followed by ` === ""` / `.length` | `scripts.reads_value` |
| `proven` is not empty and names at least one capture path (`.png`) | `scripts.no_proof` |

**v1 and the contract.** Agilize's `sign-in.js` v1 was written before this contract and differs from it: its first
statement is `var d = w.document;` before the host check (rule 2), it takes the first `#kc-login` without counting
(rule 6), and `tries > 40` allows 41 attempts. v2 fixes the three, through "How a script is made"; until then v1 runs as
observed.

### How a script is made

The order is fixed. Code comes last.

1.  **Observe** in the application's page, its DevTools console (F12 in the tab, through the desktop hand): host, form, controls,
    which fields are filled (`filled=true`, never the value). Each command, its answer and the capture are written down.
2.  **Act by hand** with the smallest command that does the job, until the effect is seen.
3.  **Stress by hand**: reload, the wrong state (an empty field, a refusal shown), a second time.
4.  **Write the function** following the contract, paste it whole into the console, see it decide right in each state.
5.  **Save it** with `version`, `hosts`, `proven` (steps 1-4, capture paths).
6.  **See it run by itself**: reload, or reproduce the state (sign out), capture without touching the page.

### Versions and rollback

File names: `<stem>.v<N>.js`, where `<stem>` is `file` without `.js` (`sign-in.js` v1 → `sign-in.v1.js`).

**Write** of new text for `file` at current version C, under the lock:

1.  Copy `<file>` to `<stem>.vC.js` (copy, never a move). If `<stem>.vC.js` already exists with different bytes (a
    crash left `<file>` ahead of `app.json`), refuse with `scripts.inconsistent` and log both; nothing is overwritten.
2.  Write the new text to `<file>.tmp`, rename it over `<file>`.
3.  Push `{version: C, file: "<stem>.vC.js", proven: <old proven>, replaced: now}` to `previous`; set `version = C+1`,
    `proven` to the new proof, `changed_by = "web-pages:<episode id>"`, `state = "proven"`.
4.  Write `app.json` (tmp and rename). A write to a `pending` entry (version 0) skips steps 1 and 3's push.

**Rollback** to version N at current version C, under the lock: refuse unless `previous` holds N (`scripts.no_version`);
copy `<file>` to `<stem>.vC.js` and push it to `previous`; copy `<stem>.vN.js` over `<file>` (copy, the `vN` file
stays); set `version = C+1`, `proven = "rollback to v<N>: " + previous[N].proven`. Nothing is deleted.

A change takes effect at the next finished page load, with no restart (observed 2026-11-26 through the desktop hand with a probe
line). A crash between steps leaves either the old `<file>` with the old `app.json`, or the new `<file>` with the old
`app.json` and the true version C safe in `<stem>.vC.js`; the next write then refuses (`scripts.inconsistent`) instead
of overwriting it. The seed never touches an existing file.

### Who may change a script

```
person ──▶ Lumi turn ──route_specialists──▶ web-pages picked? ──yes──▶ the turn is declared app_* tools
                                                   │                        │
                                                   no ──▶ app_* tools       └▶ a write shows a card ──yes──▶ disk
                                                          never declared
```

*   **The specialist** `web-pages`, in a new `src-tauri/src/web_pages_lumi.rs`, added to `config.specialists` at
    `engine.rs:272`:
    *   `competencies`: the pages of Casement's applications, their forms and controls; the applications' page scripts;
        adding a new application.
    *   `keywords`: `página`, `páginas`, `page`, `script`, `scripts`, `login`, `entrar`, `botão`, `botón`, `button`,
        `aplicación`, `aplicação`, `application`, `app`, `pwa`, `sitio`, `site`, `añade`, `adiciona`, `add`.
    *   `reads`: `app_scripts` (the bootstrap's `app_capture` joins it when that design lands).
    *   `fragment`, word for word (no client name: `check_specialists`, `instruction.rs:350-361`):
        > Web pages: Casement keeps each application's page scripts in its folder; each runs when a page of that
        > application finishes loading. To answer about them, call app_scripts with the application's id; it lists
        > the scripts with their version, hosts and how each was proven, or returns one script's text. A new or
        > changed script is made in this order and in no other: observe the live page in its developer console,
        > act there by hand, try it again on reload and on the wrong state, then write it; it checks its host first,
        > reads no field's value, acts only through the page's own control, and stops on an error the page shows.
        > You cannot save a script in this turn: give the person the proposed text and the proof, and say that
        > saving it waits for the card.
    *   Module pattern as `hunter`: `web_pages_lumi::{specialist(), entries(), declare(&mut Registry)}`, called from
        `engine.rs` `catalogue()` (`:121-131`), `registry()` (`:162-167`) and the specialists vec (`:272`).
*   **The selector.** Casement replaces `DeclareAll` (`engine.rs:300`) with `AppToolsSelector`. It runs
    `route_specialists` over the same specialists, route, message and `SPECIALISTS_PER_TURN` with the same tie-break
    Casement passes the engine (`CatalogueOrder`, `engine.rs:300`), so it reaches the engine's answer. When `web-pages`
    is picked it answers `Selection::All`; otherwise `Selection::Only(every catalogue name except the app_* tools)`.
    It routes over `ask.route` with the query removed (`split('?').next()`), as the engine routes over `screen.path()`
    (`turn/src/engine.rs:607, 658`), and it holds clones of `config.specialists` and the catalogue names taken before
    `config` moves into `Engine::start` (`engine.rs:269-278`).
*   **Two slots per turn** (`SPECIALISTS_PER_TURN = 2`, `tools/src/limits.rs:32`; four specialists today): a message
    that scores higher for two others leaves web-pages out, and the turn says it cannot change a script in that turn.
*   **Lumi** holds no `app_*` tool in any turn not routed to web-pages. **Other specialists** have none of their own.
*   **The person** may change a file by hand; Casement runs what is there. The next `app_scripts` cannot tell (open
    decision 4).
*   **A coding session** changes a seed (`SEEDS` and `adjust/<app id>/`) in a commit, by the same order.

### The tools

Phase 3 builds only `app_scripts`; the other four are the shapes the next designs start from. All five are rows of the host registry and the catalogue (`engine.rs` `registry()` and `catalogue()`). Errors are
`{"error": "<code>", "message": "<one sentence>"}`.

| Tool | Kind | Arguments | Result |
|---|---|---|---|
| `app_scripts` | `Read` | `{"app": "<id>", "file"?: "<name>.js"}` | without `file`: the application's `app.json` minus `proven` texts longer than 300 chars; with `file`: `{"file", "version", "text"}` |
| `app_script_write` | `Write`, `Operation { mutates: true, impact: High }` | `{"app", "file", "text", "proven", "hosts"?, "job"?}` | `{"file", "version"}` after the card |
| `app_script_rollback` | `Write`, same | `{"app", "file", "version": N}` | `{"file", "version"}` after the card |
| `app_capture` | `Read` | `{"address": "<https url>"}` | see "Bootstrap" |
| `app_create` | `Write`, same | the card's proposal (see "Bootstrap") | `{"id"}` after the card |

*   **Checked first, in `prepare`, before any card**: `app` is an id of the application list; `file` matches
    `^[a-z0-9-]+\.js$` and not `\.v[0-9]+\.js$`; `hosts` are lower-case host names; for a write, the table of checks.
    Codes: `scripts.unknown_app`, `scripts.bad_file`, `scripts.bad_host`, `scripts.no_version`, plus the check codes.
    A new `file` needs `hosts` and `job`; it is appended to `scripts[]`.
*   **The card** names the application, the file, the old and new version, the hosts and the first 20 lines of the text;
    titles "Change a page script of {app}" / "Alterar um script de página de {app}". `ToolKind::Write` always prepares a
    card (`tools/src/catalogue.rs:89-103`), `effective_impact` makes it `High` (`host/src/registry.rs:99-101`), and no
    write tool is declared outside the `ACTIVE` gate state (`turn/src/engine.rs:667-670`).
*   **Prerequisite**: Casement runs no card today (`hunter.rs:17-18`; no `Entry::write` in `src-tauri/src`). Phase 4
    waits for the card flow of the Lumi panel; until then the specialist reads and proposes text in the chat, and a
    coding session saves it.
*   **History**: each tool call is a step of the audit history (`docs/designs/agenda-agent-and-audit.md`) with the
    application id, the file and the new version in its subject.

### Bootstrap: a new application from a sentence (intent; its mechanism is a next design)

**Today the applications are compiled**: `const APPS` in `src-tauri/src/apps.rs`, read in 26 places of 10 files and
sent to Home and the panel by `app_list` (`src/home.ts:185`, `src/lumi.tsx:131`). An application added at run time
exists for none of them.

**Part 1, the run-time list.** A bootstrapped `app.json` has `origin: "bootstrap"` and
`site: {"category", "start", "icon"}`; its `profile` is its `id`, its kind `site`, with no donor, domain or packs. At
start Casement reads every `apps\*\app.json` with that origin into a list kept beside `APPS`; `apps::all()` returns the
compiled ones then those, and every reader of `APPS` uses it. An id equal to a compiled one, or not matching
`^[a-z0-9-]+$`, is refused and logged.

**Part 2, the flow.** "añade Notion" or an address. The turn routes to web-pages (keywords `añade`, `app`).

1.  **Resolve** the address: the one given, or the specialist asks which one.
2.  **Capture** (`app_capture`, read): opens the address in a new tab of a profile named after the proposed id (open
    decision 6) and reads only, through the page's console: `location.href`, `document.title`,
    `document.querySelector('link[rel=manifest]')?.href`, the manifest's `name`, `short_name`, `start_url`, `scope`,
    `display`, `icons`; the presence of a password field; the host a sign-in redirects to. It clicks, types and signs
    in to nothing. Result: `{"address", "title", "manifest"?, "sign_in": {"host"?, "form": bool}, "icon"?}`.
3.  **Analyse**: a PWA is a site whose page links a web app manifest; its `name`, `start_url`, `scope` and largest icon
    are taken from it. Otherwise the title, the given address, its host and the page's icon. Hosts: the start host, the
    scope's host, the sign-in host. Pending scripts: a sign-in press when a form shows and the vault holds a
    `site:<registrable domain>` entry (the fill already works, `vault/fill.rs`); others only when the capture shows
    their need.
4.  **Propose** (`app_create`, write): the card shows id, name, category, start, icon, hosts and the pending scripts.
5.  **On yes**: writes `apps\<id>\app.json`, `icon.png` and an empty `scripts\`; adds the application to the run-time
    list; Home shows it at once.
6.  **Later**: each pending entry becomes a script through "How a script is made" and `app_script_write`.

Removing an application deletes its folder and its profile: destructive, asked first with what is lost.

## Files (this plan: phases 1-3)

| File | Change | Phase |
|---|---|---|
| `src-tauri/src/app_store.rs` | new fields with defaults; `read` as `Result`; bad-file rename in `seed`; `scripts_for` runs only `proven`; one lock; tmp-rename; `write_version`, `rollback` | 1-2 |
| `src-tauri/src/web_pages_lumi.rs` | new: the specialist, `app_scripts` (entry and registry row) | 3 |
| `src-tauri/src/engine.rs` | specialist in the vec (`:272`), rows in `catalogue()` and `registry()`, `AppToolsSelector` replacing `DeclareAll` (`:300`) | 3 |
| `adjust/agilize/sign-in.js`, `SEEDS` | v2 per the contract, proven in the live page first | any |

**`app_scripts`' rows** (as `instagram_lumi.rs:48-70`): `Tool { kind: Read, effect: None, pin_required: false,
kinds: ["apps"], scope: "page", labels: ("Reading the applications' page scripts", "Lendo os scripts de página dos
aplicativos"), card_title: None, self_check: false }`; `Operation { mutates: false, outward: false, impact: Low,
title: ("Read the page scripts", "Ler os scripts de página") }`; the catalogue entry is `untrusted: true` (a script can
be changed by hand on disk). Errors: `scripts.unknown_app`, `scripts.bad_file` (the `file` rule of "The tools").

## Phases

Each phase builds, passes its tests and is seen on the machine before the next.

1.  Types and defaults; `read` as `Result`; bad-file rename; only `proven` runs; lock; tmp-rename.
2.  `write_version` and `rollback` in `app_store`, called by no tool yet (a coding session uses them through tests).
3.  The specialist, `app_scripts`, `AppToolsSelector`.

## Tests

*   Built: `app_store::tests::the_skeleton_is_made_once_and_what_is_on_disk_is_what_runs`.
*   Phase 1: an `app.json` of 9e5f7f4 loads with `state = "proven"`, `changed_by = "seed"`; an unparsable one is renamed
    `app.json.bad-*` by `seed` and left alone by `scripts_for`; a `pending` entry is not read; two threads writing
    `consulted` and a version at once both land (the lock); no `app.json.tmp` is left after a write.
*   Phase 2: a write from v1 gives v2 and `sign-in.v1.js` holds the old text; a rollback to v1 gives v3,
    `sign-in.v2.js` holds the v2 text, every `previous[].file` exists; a rollback to a version not in `previous` is
    refused; a `<stem>.vC.js` with other bytes makes the write refuse `scripts.inconsistent`.
*   Phase 3: the selector declares no `app_*` tool for "resume mis correos" and declares `app_scripts` for "cambia el
    script de login de Agilize"; it agrees with `route_specialists` on the same input, with and without a query in the
    route; `app_scripts` refuses `../x.js` and an unknown application.
*   On the machine, every script ends with a desktop-hand capture of it working by itself.

## Next designs (not buildable from this document)

The third Goldfish reading (draft 2) found that these need decisions this document does not make. Each gets its own
design, through EGM, before code:

*   **Writing after the card** (`app_script_write`, `app_script_rollback`). The library's `WriteTool` only prepares
    (`tools/src/catalogue.rs:87-96`); running the change is a `tools::Executor` (`tools/src/execute.rs:58-60`), and
    Casement has none and runs no card (`hunter.rs:17-18`). Owed: the panel's card flow, an Executor for these
    operations, each operation's `arguments` and `changes`, and the exact algorithm of the checks table (how the
    function's first statement is found; `.value` forms such as `!d.querySelector('#x').value`), with one accepted and
    one refused example per check.
*   **The run-time application list.** `App` is all `&'static str`, `APPS` a `const`, `find` returns `&'static App`
    (`apps.rs:20-37, 198-213`); besides the 26 reads of `APPS`, `apps::find` is called from `chat2chat.rs:40`,
    `preferences.rs:81`, `watchers.rs:122`, `tabs.rs:55, 66, 429, 549, 559` and `first_start.rs:257`. Owed: the type
    (for example `RwLock<Vec<&'static App>>` filled through `Box::leak`), `all()`'s signature, every file it touches.
*   **Capture and create.** A tab opens only for a known application (`tabs.rs:429`); the only page read today is
    `eval_with_callback` with 3 s (`engine.rs:62-75`). Owed, and by the rule "Web work starts in the live page" proven by
    hand in a real site's console first: how a capture tab is opened and closed, which commands read the manifest
    (fetched in the page or by Rust), how a sign-in host is detected and how long it waits, the icon's path from the
    manifest to `icon.png` (SVG, WebP, ICO), `app_create`'s argument schema, and how Home shows an icon from
    `%LOCALAPPDATA%` (`AppInfo` has no icon field). Removing an application (destructive, asked first) belongs here.
*   **Open decisions 2 and 3** change `app_scripts`' result and `tabs.rs:339-340`; they land with the first of these.
## Open decisions

1.  **Closed by the library**: a write is `High` and waits for the card.
2.  **Seed against machine copy.** PROPOSED: a seed never replaces a machine script; `app_scripts` shows the seed's
    version beside the machine's when they differ.
3.  **Hosts enforced by Casement too.** PROPOSED: Casement runs a script only when the loaded page's host is in its
    `hosts`, besides the script's own check.
4.  **A hash of each script in `app.json`**, so a change made outside the specialist shows as `changed_by: "outside"`.
    Until decided it is not detected.
5.  **Home tile.** PROPOSED: a bootstrapped application gets a tile in the category its card names.
6.  **Capture profile.** PROPOSED: the capture opens in the new application's own profile, so a sign-in the person
    does there afterwards is the application's.

## Review findings and what was done

| Finding (draft 1) | Done |
|---|---|
| A specialist cannot own tools; every tool is declared on every turn | "Who may change a script": `AppToolsSelector` |
| A specialist is a fragment of one turn, not a second agent | Overview and "Who may change a script" say so |
| Write tools need a card flow Casement does not run; "mutating" is no kind | "The tools": `ToolKind::Write`, card, prerequisite, phase 4; decision 1 closed |
| New fields break existing `app.json`; an unparsable one is overwritten | serde defaults; bad-file rename; phase 1 test |
| Tools without shapes or errors; inputs unchecked (path traversal) | "The tools" table, checks in `prepare`, codes |
| Rollback loses a version | "Versions and rollback": copy, archive first, numbered steps |
| Checkable rules without an algorithm; naming of the function | the checks table; rule 1's naming |
| Page-load write races the tool's write | one lock, tmp-rename |
| Seed text said a change reaches every installation | corrected; seeds live in `SEEDS` |
| v1 breaks rules 2, 4, 6 | "v1 and the contract" |
| Two specialist slots per turn | "Two slots per turn" |
| No files, phases, named tests | "Files", "Phases", "Tests" |
| `consulted` wording; folder per application; "shorter mark" reads backwards | corrected |
| Draft 2: write tools have no Executor after the card; run-time list has no type; capture has no mechanism | moved to "Next designs", with what each owes |
| Draft 2: `changed_by` needs an episode id tools do not get | `changed_by` records only who; the history step carries the episode |
| Draft 2: pending entries read at every load; missing and unparsable not told apart | "Only proven entries run"; `read` as `Result` |
| Draft 2: a crash then a write overwrites version C | `scripts.inconsistent` |
| Draft 2: fragment only summarised; `reads` names a later tool; selector route and clones | fragment word for word; `reads` = `app_scripts`; query stripped, clones before `Engine::start` |
| Draft 2: `app_scripts` rows unspecified | "`app_scripts`' rows" |
