# SP-B: packs, the guard, page scripts and the site ledger
<!-- rev:009 (RFC 3339) 2026-12-09T17:39:42Z -->

*   **Author:** the operator (owner of the decisions); drafted by the Casement session
*   **Date:** 2026-11-22
*   **Status:** draft 3. Three Goldfish read draft 1 (readiness, design, code accuracy) and two read draft 2
    (readiness, design); all said not ready. `packs-and-page-scripts/review-1.md` and `review-2.md` hold their
    findings and what was done with each. No Goldfish has read draft 3. The operator was not asked: every value
    marked PROPOSED is the conservative default, and "Open decisions" lists each one
*   **Source:** the earlier umbrella design (removed from this repository): SP-B, CUJ 3, "A plugin is a pack", "What may
    happen on a page", "Two ledgers", ST-22 to ST-26; `platform-architecture.md` lines
    28, 214-216, 247-248, 365, 405, 416; brief in `packs-and-page-scripts/concepts_brief.md`
*   **Read at:** Casement `feat/base-start` feaa695; the Lumi specification and library at the commit `shared/specs`
    pins, f10e6cc; `wry` 0.57.3 (`Cargo.lock`); the earlier applications' source only, at their own commits
*   **Unblocks:** slice P5b (`docs/BACKLOG.md:27`)

## Overview

A domain's runtime holds no webview. Since P5a it can ask the shell for the address and the title of a page open in
one of its own applications. This document says how it reads what such a page shows.

The answer has four parts. A **pack** is a manifest and script files for one site, owned by the shell. The **guard**
checks a pack's scripts before any runs. A **script** is run by the shell, in a site tab, when a runtime names it. The
**site ledger** paces script runs; counting page loads waits for the first slice in which the machine starts one.

The first cut carries one pack, one script, one request and one tool: the postings listed on the LinkedIn jobs page
that is open in Job Search.

This document is self-contained: the guard's rule table, the manifest's types, the text the shell evaluates and the
algorithm of the one script are written here. A donor's `file:line` is provenance, never a place the builder must
read.

## The Problem

*   The page host evaluates one fixed text, `document.title` (`src-tauri/src/page_host.rs:70`), and its head comment
    leaves content, scripts and packs to P5b (`page_host.rs:6-7`).
*   The umbrella design describes packs for one process. The architecture then
    split the application in two processes and kept one sentence on packs: a pack is a folder read at run time, named
    by an application, and the guard stays in the shell (`platform-architecture.md:247-248`). It does not say what a
    runtime may ask, what the shell checks, or which crate holds the parser.
*   The donors read pages in a signed-in profile. A script that runs there can read what the person can read. What
    text may run, who may ask for it and what may come back are security rules, and none is written for Casement.
*   A site tab has no navigation restriction (`src-tauri/src/tabs.rs:228-245` sets none), so a tab of Job Search can
    be on any origin, in the signed-in profile.
*   The Lumi specification has rules for text that comes from outside the host (`spec/02` section 4.7 step 7,
    R-02.90 to R-02.94) and declares a read tool untrusted unless it says otherwise (`spec/19` section 5.1, line 676).
    It has no rule about page scripts. `spec/26` section 25.4 (PROPOSED) covers reading a site with no person asking.

## Goals

*   G1. A runtime reads the content of a page of its own application through the shell, and through nothing else.
*   G2. The only JavaScript the shell evaluates in a site tab is text shipped in the application: a pack's script
    named by id, or one of the two fixed texts that exist today, both `document.title` (`page_host.rs:70` for a
    runtime's `page` ask; `src-tauri/src/engine.rs:58` for the shell's own `page_read`).
*   G3. What a page returns is bounded by the shell and reaches the model only through the library's fence, applied
    in the shell after the runtime has answered.
*   G4. The history of a read holds counts and names, never page content and never the page's address.
*   G5. One real read works end to end with no paid turn.
*   G6. A read that failed never looks like a page with nothing on it.

## Non-Goals

*   Anything that changes a page: typing, pressing, scrolling, paging, sign-in fill. Page level `adjust`, cards and
    the gate are P5c and later.
*   A page load started by the machine, and therefore the count of page loads, `/ledger` and the six-in-sixty floor
    (R-22). The first cut reads the page the person opened.
*   Loading a pack from a folder at run time (CUJ 3). See "What this document contradicts" and D-1.
*   Home built from packs' entries (ST-24).
*   The model ledger, host jobs and the task runner. The SP-B row of the umbrella names them
    (the earlier umbrella design); they belong to P5e and wait for the Lumi specification's answer on host jobs
    (`docs/BACKLOG.md:30`). This document covers ST-22 to ST-26 only, as `platform-architecture.md:365` scopes it.
*   Drawing in the panel what the library removed from a result (R-02.94). Nothing draws it today for any tool
    (`docs/BACKLOG.md:25`); it is a distance of this host recorded in the as-built reading, and Q-9 asks where it is
    drawn. P5b-1 does not widen it and does not close it.
*   The earlier applications' other twelve job-board packs, Instagram's pack, the earlier browser application's portal plugin.
*   macOS and Linux. Windows first.

## Definitions

| Term | Meaning here |
|---|---|
| Pack | A manifest (`pack.json`, format 1) and the script files it names, for one site. Data, never Rust code |
| Script | One entry of a pack's `extractors` list: a file holding one JavaScript expression, with at most one module file placed before it. Named `<pack id>/<extractor name>` |
| Composed text | The exact text the shell evaluates for a script. Written literally in R-8 |
| Guard | A text scan of every script file, done when a pack is loaded (R-5). A file that contains a banned construct refuses the whole pack |
| Site | One application's browser profile (`<app data>/profiles/<profile>`, `src-tauri/src/tabs.rs:6`) |
| Site ledger | The shell's record, per profile, of when each script last started |
| Page level | A pack's ceiling for what its scripts do to a page: `read` or `adjust` (the earlier umbrella design). Only `read` exists in this document |
| Run | One admitted evaluation of a script's composed text in one tab |
| Run facts | What the shell itself knows of a run: pack, version, hash, script, `seen`, `rows`, `hidden`, `bytes` (R-29) |

## Threat model

| Who | What they can do | What stops it |
|---|---|---|
| The page | Its own JavaScript shares a world with the script. It can change the DOM, replace built-in functions and so make a script return any value, of any size, throw, or never return | R-14 to R-19: a deadline, a tab that stays busy, size, shape and count bounds checked by the shell; R-24: the runtime keeps only rows that fit its type; R-27: the fence |
| The page | Take the tab to another origin whose address looks like the site's | R-10 step 6: the match is on a parsed address with the host compared exactly; R-16 compares again after the value arrives |
| The page | Put megabytes of text in its own address with `history.pushState` | R-11: the address is never exported; the shell only compares it |
| The page | Write text addressed to the assistant into a posting's title, in characters no reader sees, or in an element it hides | R-27: the library strips invisible characters and fences every string in the shell; the script skips elements that are not rendered (first cut, "Script"); the label and the gate of `spec/02` section 4.7 bind as for any untrusted read |
| The page | Put markup in a title so that the shell's own webview, which has Tauri capabilities, runs it | R-31: a value from a script is drawn as text only |
| The page | Make a script fail so the assistant says "there is nothing on this page" | R-17, R-24: a failed or empty read is a refusal with its own detail, never an empty list |
| A runtime (a bug, or a process that took the worker over) | Ask for any script, of any pack, on any tab; send script text | R-9, R-10: it sends two names and nothing else; the pack must belong to an application of the domain the pipe belongs to, and the tab to that application |
| A runtime | Answer the shell with text other than what the shell handed it, or with false counts | R-27: the fence and the control-character pass run in the shell on the runtime's answer; R-29: the step's facts are the shell's own, never the runtime's |
| A runtime | Put a page's text in the `detail` of a refusal, which the library hands the model with no fence and no label (`dispatch.rs:257-282`) | R-27b: the shell never forwards a detail a runtime wrote, for any domain tool |
| A runtime | Ask for a script during a call of another tool, answer rows without having asked, or ask twice under one id | R-10 step 3 and R-29: the id is bound to the tool's one script; one admitted run per id; an answer with no run is `script.not_run` |
| The page | Navigate between the address check and the evaluation, so the text runs in another document | R-16: a navigation that started, or any change of the live address, between admission and arrival drops the value |
| A script's author (us) | Write a script that fetches, navigates, scrolls, waits, presses or stores | R-5, R-6: the guard. It is a lint for the authors of packs shipped in the application. It is not containment: JavaScript can assemble any name at run time (`const w = window; w["fe" + "tch"]`), and nothing here stops a hostile author |
| A process of the same Windows user | Replace a file on disk | In the first cut no script is read from disk (R-2). Outside this design's protection once D-1 changes, as the umbrella states |
| The site | Restrict the account for automated use | The first cut starts no load, scrolls nothing and runs one evaluation per request; R-15 and R-21 keep runs from piling up |

The page has no channel to the shell: a site tab is a remote page with no Tauri capability
(`src-tauri/capabilities/` has no `remote` entry). This design adds none.

One cost is accepted and stated: the value a script returns crosses from the page's process into the shell before
any bound can be applied (R-17). A hostile page can make that value large. The shell drops it on receipt; whether
WebView2 itself limits it is not verified.

## Rules

### Packs and where they live

*   **R-1.** A pack's files live in the repository at `packs/<pack id>/`, and that folder holds nothing else:
    `pack.json`, `extract/<name>.js`, at most one `lib/<name>.js`. What tests a pack lives outside it, in
    `packs-tests/<pack id>/` (the composed text, the fixtures, the front-end test; see the harness). A new workspace
    crate, `crates/packs` (package `packs`), holds the manifest's types, the loader, the guard, the address patterns,
    the composition of a script's text and the checks of a result. It depends on `serde`, `serde_json`, `url` (2.5.8
    is in `Cargo.lock`) and `sha2` 0.10 (`Cargo.lock` holds 0.10.9 and 0.11.1 as others' dependencies; the crate
    asks for `"0.10"` and so adds none), and on no workspace crate. It has no Tauri type, so all of it is tested with
    no webview.
*   **R-2.** PROPOSED (D-1). The packs are compiled into `crates/packs` with `include_str!`, in one table, the way the
    donors do. No pack file is read from disk at run time. The loader replaces every CRLF with LF in each file's text
    before it parses, composes or hashes, and a new `.gitattributes` holds `packs/** text eol=lf` and
    `packs-tests/** text eol=lf`, so the composed text and its hash are the same on every checkout.
*   **R-2a.** The rules about a pack's folder (the id equals the folder's name; a file the manifest names is present;
    no file is present that the manifest does not name) cannot be seen by the loader, which gets texts from a table.
    They are checked by a test of `crates/packs` that reads `packs/` in the repository and compares each folder with
    the table: same ids, same files, nothing more. A runtime folder loader (D-1) would make them the loader's.
*   **R-3.** Only the shell (`casement`) links `packs`. It is never in the closure of `casement-worker`, a contract
    crate, a store crate or a domain crate: `packs` is added to the forbidden list of `casement-worker`, `ipc`,
    `jobs`, `jobs-contract`, `jobs-store` and `broker` in `RULES` (`crates/ipc/tests/architecture.rs:14-30`),
    and gets its own row (`packs` may not contain `tauri`, `rusqlite`, `ipc`, `broker` or any workspace crate). A
    runtime therefore cannot hold a script's text.
*   **R-4.** The manifest is a subset of the donors' format 1, with their member names. Its JSON types:

    | Member | Type | Rule |
    |---|---|---|
    | `format` | number | must be `1` |
    | `id` | string | 1 to 32 characters of `a-z`, `0-9`, `-`; equals the folder's name (R-2a) and the table's key |
    | `version` | string | `<digits>.<digits>.<digits>` |
    | `title` | string | 1 to 80 characters |
    | `description` | string | at most 300 characters |
    | `match` | array of string | 1 to 16 address patterns (R-4a) |
    | `permissions` | object | must be exactly `{"read": ["dom"]}`: page level `read` |
    | `extractors` | array of object | exactly 1 in the first cut, at most 16 by the format |
    | `extractors[].name` | string | 1 to 32 characters of `a-z`, `0-9`, `_` |
    | `extractors[].file` | string | `extract/<name>.js` |
    | `extractors[].output` | string | 1 to 64 characters of `a-z`, `0-9`, `.`, `_` |
    | `extractors[].modules` | array of string, optional | at most 1 entry, `lib/<name>.js` |
    | `extractors[].limits` | object | all three members required |
    | `…limits.max_runtime_ms` | number | 250 to 4,000 |
    | `…limits.max_output_bytes` | number | 1 to 20,000 (R-17) |
    | `…limits.min_interval_ms` | number | at least 250 |

    A manifest larger than 32 KiB, an unknown member, a member of format 1 this subset leaves out (`routes`,
    `components`, `ready`, `held`, `intents`, `inject`, `actions`), or a file the manifest names that the table does
    not hold, refuses the pack. A file in the folder that the manifest does not name fails R-2a's test. Nothing is
    ignored silently: a pack that needs `routes` does not load half.
*   **R-4a.** An address pattern is checked twice. First as raw text: it begins with `https://`, and between that
    and the next `/` there is no `:`, no `@` and no `*` (so a port is refused even when it is `:443`, which the
    parser would drop), and it holds no `?` and no `#`. Then parsed (`url::Url`): scheme `https`; no user name and no
    password; a path that begins with `/` and holds at most one `*`, as its last character. Any other shape refuses
    the pack at load. A page's
    address **matches** a pattern when, parsed the same way, its scheme is `https`, it has no user name or password,
    its port is the default one, its host equals the pattern's host exactly (the parser lower-cases a host; a host
    with a trailing dot or a longer look-alike host is another host), and its path equals the pattern's path, or,
    for a pattern ending in `*`, begins with the path before the `*`. The page's query and fragment take no part.
*   **R-5.** The guard scans each script file and the composed text. Sizes: a file at most 64 KiB, the composed text
    at most 192 KiB. It scans names wherever they occur, comments and strings included, and over-refuses on purpose.
    A script that trips it is rewritten, never exempted. A change to the table below is a change to this document.
    The guard scans the module and extractor files, not the shell's wrapper (R-8), which the shell writes (its opening names `window.location`, which the table refuses in a pack's file); the composed
    text is scanned for size only.

    What the guard is: a lint that keeps the authors of shipped packs inside page level `read`. What it is not:
    containment. An alias (`const w = window`) or `document.defaultView` defeats every Computed rule, and a name
    can be built from pieces. It is enough only while R-2 holds, because every script is then reviewed code of this
    repository. It is **not** sufficient for a pack loaded from a folder (D-1).

    How a rule is matched (an identifier is a run of ASCII letters, digits, `_` and `$`; a "whole identifier" has no
    such character on either side). Word, Member, Computed, Method, Call and Assign compare case-sensitively, so
    the wrapper's and a script's `function` is not `Function`:

    | Kind | Matches |
    |---|---|
    | Word | the name as a whole identifier, anywhere |
    | Member | the whole identifier followed, after optional white space, by `.`, `?.` or `[` |
    | Computed | the whole identifier followed, after optional white space, by `[` |
    | Method | the whole identifier named as a member and called. Named: preceded, before optional white space, by `.` (which covers `?.`: `el.click`, `el?.click`), or standing alone inside one pair of quotes (`"`, `'` or a backtick) inside brackets, white space allowed inside them (`el["click"]`, `el?.['click']`). Called: followed, after optional white space, by `(`, or by `?.` and then `(` (`el.click?.()`, `el["click"]?.()`). A name that is only read (`el["click"]`, `el.remove ? 1 : 0`) or is a longer key (`list["clicked"]()`) does not match |
    | Call | the whole identifier not preceded by `.` and followed, after optional white space, by `(` |
    | Assign | the whole identifier preceded by `.` and followed, after optional white space, by `++`, `--`, or an assignment operator: `=` that is not `==`, `===` or `=>`, or one of `+=` `-=` `*=` `/=` `%=` `**=` `<<=` `>>=` `>>>=` `&=` `\|=` `^=` `&&=` `\|\|=` `??=`; or preceded, before optional white space, by `++` or `--` |
    | Text | the literal text, ASCII case-insensitive |

    The rule table. "Donor" rows are the earlier job-search application's, unchanged. "Read" rows
    are added by this document for page level `read`; the donor allowed them because its scripts scrolled and were
    polled.

    | Group and reason | Kind | Constructs | Origin |
    |---|---|---|---|
    | Network and cross-site: nothing a script does may leave the page | Word | `fetch`, `XMLHttpRequest`, `WebSocket`, `EventSource`, `sendBeacon`, `Worker`, `SharedWorker`, `postMessage` | Donor |
    | | Method | `.open(` | Donor |
    | | Word | `Image`, `navigator`, `RTCPeerConnection`, `WebTransport`, `BroadcastChannel`, `createElement`, `createElementNS` | Read |
    | | Call | `open(`, `alert(`, `confirm(`, `prompt(`, `print(` (the last four block the tab) | Read |
    | Dynamic code: the text the guard read is the text that runs | Word | `eval`, `Function`, `import`, `importScripts`, `constructor`, `__proto__` | Donor |
    | | Word | `Reflect` | Read |
    | | Text | `\u`, `\x` (an escape spells a name the Word rules would not see; a script needs neither) | Read |
    | Time: a script is one synchronous expression | Word | `setTimeout`, `setInterval` | Donor |
    | | Word | `requestAnimationFrame`, `requestIdleCallback`, `queueMicrotask`, `Promise`, `async`, `await`, `MutationObserver`, `IntersectionObserver`, `ResizeObserver`, `addEventListener` | Read |
    | Markup injection | Text | `<script` | Donor |
    | | Method | `.write(`, `.writeln(` | Donor |
    | | Word | `insertAdjacentHTML` | Donor |
    | | Assign | `.innerHTML`, `.outerHTML` | Donor (the donor matched `=` only) |
    | The browser's own APIs | Member | `chrome`, `browser` | Donor |
    | Hiding a name: computed access on the global object | Computed | `window[`, `globalThis[`, `self[`, `top[`, `parent[`, `this[` | Donor |
    | | Word | `defaultView`, `frames` | Read |
    | The person's data and state | Word | `cookie`, `localStorage`, `sessionStorage`, `indexedDB`, `caches` | Donor |
    | | Word | `value`, `password`, `FormData`, `clipboard`, `forms` (a read script takes text the page draws, never what a field holds) | Read; replaces the donor's Assign `.value =` |
    | Writes to the page: a script reads | Method | `.click(`, `.submit(`, `.requestSubmit(`, `.dispatchEvent(`, `.setAttribute(`, `.removeAttribute(`, `.appendChild(`, `.insertBefore(`, `.removeChild(`, `.replaceChild(`, `.remove(`, `.append(`, `.prepend(`, `.replaceWith(` | Donor |
    | | Method | `.before(`, `.after(`, `.replaceChildren(`, `.toggleAttribute(`, `.insertAdjacentElement(`, `.insertAdjacentText(`, `.setAttributeNS(`, `.attachShadow(` | Read |
    | | Assign | `.textContent`, `.href`, `.src` | Donor (the donor matched `=` only) |
    | | Assign | `.innerText`, `.className`, `.checked`, `.selected`, `.disabled`, `.hidden`, `.nodeValue`, `.data`, `.title`, `.name` | Read |
    | | Member | `style`, `classList` (a script reads how an element is drawn with `getComputedStyle`, never through `style`) | Read |
    | | Method | `.focus(`, `.blur(`, `.select(` | Read |
    | | Word | `execCommand` | Read |
    | Navigation and the address | Word | `location`, `history` (a script reads an anchor's own `href` and never the page's address) | Read; replaces the donor's Assign `location =` |
    | | Method | `.assign(`, `.reload(`, `.pushState(`, `.replaceState(` | Read |
    | Scrolling: page level `adjust` | Method | `.scroll(`, `.scrollTo(`, `.scrollBy(`, `.scrollIntoView(` | Read |
    | | Assign | `.scrollTop`, `.scrollLeft` | Read |

    A violation names the construct and the 1-based line of its first occurrence.

    Traps for a script's author, all caught by A-1: a local variable named `style`, `value`, `location`, `history`,
    `name` used as `x.name =`, or `frames`; a result built with `out.hidden = n` (build the object as a literal); a
    comment whose sentence ends in "browser." or "style.".
*   **R-6.** Every pack is loaded and guarded when the shell starts, before any tab opens. A pack that fails is not
    loaded: its scripts answer `not_found`, and the reason is kept as pack id, file, construct and line. A test loads
    every compiled-in pack, so a refused pack fails the build's tests before it reaches a person.
*   **R-7.** An application names its packs: `App` (`src-tauri/src/apps.rs:20-32`) gains `packs`, a list of pack
    ids. The application `jobs` (`apps.rs:57-65`, domain `jobs`) names `linkedin-jobs`. A pack no application
    names is refused at start.
*   **R-8.** A script's composed text is built once, at load, and kept with its SHA-256. It is exactly this, with
    one line break between parts and nothing else added:

    ```js
    (function () {
    "use strict";
    try {
    {
    const o = window.location.origin;
    const p = window.location.pathname;
    let here = false;
    if (typeof o === "string" && typeof p === "string") {
    <one block for each pattern of the pack, in the manifest's order>
    }
    if (!here) {
    return {"elsewhere": true};
    }
    }
    <the module file's text, when the extractor names one>
    return (
    <the extractor file's text: one expression>
    );
    } catch (e) {
    return {"failed": true};
    }
    })()
    ```

    **The opening tests the document (rev 006).** The first block is written by the shell from the pack's `match`
    patterns (R-4a) and from nothing else. `<origin>` is `https://` and the pattern's host, and every string is a
    JSON literal written by `serde_json`.

    **The shell's text calls nothing of the page (rev 008).** The page shares the script's world and can replace
    every global function, every constructor and every method of a prototype (`String`, `startsWith`, `indexOf`,
    `RegExp`, the Array methods) before the script runs. The review of 2026-11-22 found that the opening of rev 006
    called `String(...)` and `indexOf`, so a page elsewhere could answer for both and have the pack's script run in
    it. So the text the shell writes, opening and closing, holds **no call and no method**: no `(` after a name
    other than the wrapper's own `(function () {` and its final `()`, and no member access other than
    `window.location.origin`, `window.location.pathname` and `.length`. It reads the two members of
    `window.location` straight into locals (a page cannot redefine `location` or its `origin` and `pathname`: they
    are unforgeable in the platform), asks `typeof` of each and takes anything that is not a primitive string for a
    document elsewhere, and compares with `===`, `.length` and index access on those two primitive strings, which
    no prototype takes part in. The block of an exact pattern is

    ```js
    if (o === "<origin>" && p === "<path>") {
    here = true;
    }
    ```

    and of a pattern ending in `*`, with `<n>` the length of the path before the `*` in UTF-16 units,

    ```js
    if (o === "<origin>" && p.length >= <n>) {
    const w = "<path before the *>";
    let i = 0;
    while (i < <n> && p[i] === w[i]) {
    i += 1;
    }
    if (i === <n>) {
    here = true;
    }
    }
    ```

    The markers `{"elsewhere": true}` and `{"failed": true}` are object literals. A test of `crates/packs` reads the
    shell's own text with its string literals emptied and fails on any call, method or other member (it fails for
    `String(`, `.startsWith(`, `.indexOf(`, `.slice(`, `window.origin`, `document.URL`); a test of the script in
    `jsdom` replaces `String`, `String.prototype.startsWith` and `indexOf`, `Array.prototype.includes` and
    `Object.prototype.toString` with versions that answer for the pack, stands the document at `/feed/`, and must
    get the marker back with the replaced `String` never called.

    **What this does and does not settle.** *Where* a script runs no longer depends on anything the page controls.
    *What* it reads still does: the pack's own module and extractor run in the page's world and call the page's
    functions (`getComputedStyle`, `URL`, the String and Array methods), so a page the pack does read can lie to it
    about its own content. That is accepted: the content is the page's to begin with, it goes to the model fenced
    as untrusted (R-27), and the shell checks its shape (R-17). One residual is accepted too: a document of the
    same origin can move itself to a matching path with `history.pushState` and so be "the pack's site" by path
    while showing something else. It is the same origin, the one the pack was written to read, and what it shows is
    again content the page controls. The origin and
    the path are read once, into two locals of a block of their own, before any line of the pack. A document that
    matches no clause answers the fixed marker `{"elsewhere": true}` and reads nothing: no text of that document is
    in the value. The text is the same for every run of a pack, whatever page the run reads, so the hash stays the
    pack's. This closes the window R-16 cannot: a navigation that completes after the shell's last check and before
    the evaluation makes the text run in the new document, and the text itself then refuses. The guard does not
    scan this block (R-5): the shell wrote it.

    The hash is the SHA-256 of the composed text as built here, which ends with `})()` and no line break. The pin
    file `packs-tests/<pack>/composed/<script>.js` ends with one line break, which the test of A-1 trims; a hash of
    the file as it is on disk is therefore another number than the one `/packs` shows.

    Everything a module declares is local to that function: nothing is assigned to the page's global object, so the
    site cannot see it and a second run redeclares nothing. The catch returns a fixed marker and no text of the page
    or of the error. No value from a runtime, from a tool call or from a page is ever joined into the composed text.
    The first cut's script takes no argument. When arguments arrive they are data the manifest declares, bounded, and
    they enter the text only as one JSON literal written by `serde_json`; that is a later revision of this document.

### What a runtime asks

*   **R-9.** A runtime asks the shell with a new name, `script` (PROPOSED, D-7), beside `store` and `page`
    (`contracts/jobs/src/lib.rs:30`): a constant `SCRIPT` in `crates/ipc/src/runtime.rs` beside `STORE` (line 34)
    and `PAGE` (line 39). The body is exactly `{"pack": "<id>", "script": "<name>"}`, with an optional
    `"application"` as in `page` (`page_host.rs:113-136`). Any other member is `invalid`.
*   **R-10.** The checks, in order, each ending the request:
    1.  the domain is the one of the pipe the frame came on;
    2.  the domain's registry entry lists `script` among what it may ask (`Domains::may_ask`,
        `src-tauri/src/registry.rs:128-130`), else `unauthorized`;
    3.  the frame carries a correlation id the shell issued to that domain and has not taken back
        (`Broker::caused`, `crates/broker/src/lib.rs:161-168`): no id, an empty one or one not in flight is
        `unrecorded`; an id issued to another domain is `unauthorized`. A page is read only for a recorded step. A
        domain with no store is never issued an id (`Broker::admit`, `lib.rs:126`), so it cannot ask. The broker
        knows a domain and no tool, so the pack host adds its own check: the id must be one that `route` **expected**
        for exactly this pack and script (R-29), and must have had no admitted run yet. An id of a call of a tool
        that names no script, or another script, or an id that already ran once: `unauthorized`;
    4.  the body is well formed, else `invalid`;
    5.  the **allowed applications** are those of the domain that name the pack (R-7), and, when the body names an
        `application`, that one only if it is among them. None: `unauthorized`. The pack is loaded and has that
        script, else `not_found`;
    6.  the tab is chosen among the tabs whose application is allowed and whose **live** address (the webview's own
        `url()`, never the address the tab strip remembers) matches one of the pack's patterns (R-4a): the active tab
        when it is one of them, else the one of them that was active most recently. A tab whose address cannot be
        read is not among them. None: `not_found` with the fixed detail "no page this pack reads is open";
    7.  the tab is not **stalled** (R-15), else `internal`, not retryable, with the fixed detail
        `script.page_stalled`;
    8.  the tab is not busy (R-15), else `busy` with the fixed detail "a script is still running in that tab";
    9.  the ledger admits the run (R-21), else `busy` with the fixed detail "that script ran less than its interval
        ago" followed by the milliseconds left.

    A run is **admitted** when all nine pass. From then on it has run facts (R-29), whatever its outcome.

    **Two reservations (rev 006).** The order above is the order of the refusals; the build adds two reservations
    so that no two asks pass a check together.

    *   **The id.** Step 3's "has had no admitted run yet" is decided and reserved under one lock, before steps 4
        to 9: the id is marked as being asked. A second ask under that id, while the first is between step 3 and
        its admission, ends `unauthorized`, whatever tab it would have read. A refusal at steps 4 to 9 gives the id
        back (it left no run facts); an admitted run keeps it for good.
    *   **The tab.** Steps 7 and 8 and the insertion of the tab's pending run happen under one lock, **before** the
        address the run is admitted on is read. The tab is first chosen by step 6; once it is reserved its live
        address is read again and must match the pack, else the reservation is given back and the request ends
        `not_found`, "no page this pack reads is open". A `Started` of that tab from the reservation on is
        therefore seen: when one fired before the ledger was asked, the request ends `conflict` (R-16) and
        evaluates nothing, and no interval is counted. Step 9 follows; a refusal there gives the tab back.
*   **R-11.** The answer is `{"pack", "version", "script", "output", "value"}`: the pack's id and version, the
    script's name and its `output` name, and the checked value (R-17, R-18). The page's address is not in it and is
    never handed to a runtime by this ask: the shell compares it (step 6, R-16) and exports nothing of it.
*   **R-12.** The ask is answered on its own thread, as every ask is since feaa695 (`answer_aside`,
    `src-tauri/src/supervisor/mod.rs:1493`), and counts in the bound of asks in flight per runtime (16).

### Evaluation

*   **R-13.** The shell evaluates a script's composed text once, with the call P5a uses (`eval_with_callback`,
    `page_host.rs:70`). A script is synchronous: its value is the plain object the wrapper returns. What the callback
    hands back, as `wry` 0.57.3 does it (`webview2/mod.rs:1453-1515`):

    | The page | The callback gets | The request ends |
    |---|---|---|
    | the wrapper returns an object | the object's JSON text | by R-17 |
    | the script throws inside the wrapper | the JSON text of `{"failed":true}` | `internal`, detail `script.failed`, not retryable |
    | the composed text throws outside the wrapper (a syntax error) | an empty string | `internal`, detail `script.result_malformed`, not retryable |
    | no result object comes back | never called | `deadline` (R-14) |

    The donors' wrapper that sleeps, scrolls and is polled is not carried: scrolling is page level `adjust`.
*   **R-14.** The wait is the script's `max_runtime_ms`, at most 4,000 ms. With no answer the request ends
    `deadline`, retryable. The deadline ends the wait and not the evaluation: the value that arrives later is
    dropped.
*   **R-15.** One script runs in a tab at a time. A tab has a **pending run** from the moment a run is admitted until
    the first of: its value arrives (in time or late), the tab starts a navigation (the page-load hook's `Started`
    event only; `Finished` changes nothing), the tab closes. While the pending run is inside its deadline the tab is
    **busy**: a request ends `busy` (R-10 step 8), retryable, and evaluates nothing, so retries cannot queue
    evaluations behind a page. Once the pending run has passed its deadline the tab is **stalled**: the run itself
    ended `deadline` (R-14), and every request for that tab ends `internal`, not retryable, `script.page_stalled`
    (step 7), and evaluates nothing, until the late value arrives or the tab navigates or closes. There is no
    counter and nothing to reset: the pending run is the whole state, and a late value or a `Started` clears it. So
    a page that never answers is refused as stalled, never as "ask again".
*   **R-16.** The shell keeps, with the pending run, the tab's full live address at admission. The value is dropped
    and the request ends `conflict`, retryable ("the page changed under the read"), when either holds at arrival:
    the page-load hook reported `Started` for that tab since admission (the value may belong to another document,
    even when the tab is back on a matching address), or the live address read again differs from the one at
    admission in any part, query and fragment included. The comparison happens inside the shell.

    The address "at admission" is the one read after the tab was reserved (R-10, "Two reservations"). A third case
    ends the same way (rev 006): the value is the marker `{"elsewhere": true}` of R-8, which the text answers when
    the document it ran in is no page of the pack. The request ends `conflict`, retryable, with the same fixed
    detail; the run was admitted, so it has run facts (outcome failed, `conflict`, with `bytes`) and counts for the
    interval of R-21. In the result checks of R-17 the marker stands beside `{"failed": true}`: it is recognised
    after the size, JSON and depth checks and before the members are read.
*   **R-17.** The shell checks the callback's text, in this order, before anything else reads it. `bytes` is the
    UTF-8 length of that text as WebView2 wrote it, escapes included (how it escapes `<` is not verified; a result
    dense in such characters fails closed as too large).

    | Check | Fails as |
    |---|---|
    | at most the script's `max_output_bytes` (at most 20,000) | `internal`, `script.result_too_large` |
    | parses as JSON, nested at most 4 levels | `internal`, `script.result_malformed` |
    | is the marker `{"failed":true}` | `internal`, `script.failed` |
    | is an object with exactly `rows` (an array), `seen` (a whole number, 0 to 10,000) and `hidden` (a whole number, 0 to 10,000) | `internal`, `script.result_malformed` |
    | `rows` has at most 20 elements; each is an object of at most 8 members; each key is 1 to 32 characters of `a-z` and `_`; each value is a string of at most 160 bytes | `internal`, `script.result_malformed` |

    All are not retryable. The value is dropped whole; nothing of it is logged.
*   **R-17a.** The probe: why a read saw nothing (added in draft 4, after the first run on the real page answered
    `seen` 0 with five cards on screen, and nothing said why). A script MAY add a fourth member `probe` to its result,
    and only when `seen` is 0 and `rows` is empty; with any other result a `probe` fails `script.result_malformed`.
    The shell accepts exactly this shape and refuses any other the same way:

    | Member | Shape | Bound |
    |---|---|---|
    | `counts` | an object with exactly `walked`, `visited`, `anchors`, `jobs`, `current`, `posting`, `jobid`, `iframes`, `shadows`, `buttons` | each a whole number, 0 to 10,000 |
    | `shapes`, `current` | arrays of strings | at most 8 each, 60 bytes a string |
    | `others` | an array of strings | at most 4, 60 bytes a string |
    | `attrs` | an array of strings | at most 8, 40 bytes a string |

    Every string is made only of `a-z`, `0-9`, `/`, `_`, `#`, `*`, `?` and `-`, so a sentence, a quote, a space or
    markup cannot ride in one. What the script of the first pack puts there: `walked` is the elements its own walk
    visited and `visited` those the probe visited (at most 6,000, rendered or not, entering no shadow root);
    `anchors` all links; `jobs` links to `www.linkedin.com` under `/jobs`; `current` links whose query has the key
    `currentJobId`; `posting` links of either posting form (step 2 of the script), rendered or not (above 0 with `seen` 0 means the links are
    there and the rendering rule left them out); `jobid` elements with an attribute whose name holds `job-id`;
    `iframes`, `shadows` (elements with an open shadow root) and `buttons`. `shapes` and `current` are distinct path
    shapes of the links under `/jobs`, without and with that key; `others` the shapes of other links, given only
    when no link is under `/jobs`; `attrs` distinct attribute names that hold `job`. A path shape keeps the first two
    segments of a path under `/jobs` (the first one of any other path) as lower-case letters when 24 characters or
    fewer, and makes every later segment `#` when it is all digits and `*` otherwise: a slug can be a person's or a
    posting's words and is never kept. No text of the page, no query's content, no attribute's content.

    The shell takes the probe out of the value before the runtime is answered, keeps it with the run's facts (R-29)
    and writes it into the step's `script` member; `/history` prints it on lines of its own. It is never in the
    runtime's answer, the tool's result or a refusal's detail: the model does not get it. It is counts and shapes of
    the page's structure, the nearest the history comes to the page; it is kept because without it a rule that finds
    nothing cannot be corrected from evidence, the shell having no other way to look at a page.
*   **R-18.** The shell changes one thing in the value: in every string, each C0 or C1 control character (U+0000 to
    U+001F, U+007F to U+009F) becomes one space, so a title cannot carry a line break or an escape sequence. It does
    not remove invisible characters: the library's fence does, in the shell, and counts them (R-27). Removing them
    here would make that count zero and silence the sentence R-02.92 asks for.
*   **R-19.** A webview that refuses to be read ends `internal`, retryable. A tab that closes during the wait ends
    `not_found`.

### The site ledger

*   **R-20.** The ledger is the shell's, in memory, in a new module `src-tauri/src/site_ledger.rs` with no Tauri
    type. It is keyed by profile and script. It holds, for each, when the last admitted run **started**. It holds no
    address.
*   **R-21.** A script may start again only `min_interval_ms` after its last admitted run started in that profile,
    whatever that run's outcome (`deadline`, `conflict` and `internal` runs count as much as a good one). The floor
    is 250 ms; the first pack sets 2,000 ms. A request that comes sooner ends `busy` (R-10 step 9), retryable.
    PROPOSED (D-3): the shell refuses; it does not hold the request.
*   **R-22.** Not in the first cut: counting page loads, the floor for machine-started loads (six loads in sixty
    seconds, one driven tab at a time, the earlier umbrella design) and `/ledger`. Nothing in this slice starts a
    load, so nothing would ask. The first slice that makes the shell navigate a site tab for a runtime or for Lumi
    builds them: it counts only the `Started` event of the page-load hook (`tabs.rs:241-244` passes both `Started`
    and `Finished`), captures the profile in `page_builder` (the hook's closure holds the tab id today), asks the
    ledger before the load, and waits or refuses with the reason (ST-26's signal). A change of address a site makes
    without a load (the history API) is not a load and is not counted.
*   **R-23.** `/packs` prints one line per pack: id, version, each script with the first 12 hexadecimal characters
    of its hash, and `loaded` or the refusal (file, construct, line). Example:
    `linkedin-jobs 0.2.0 listing 3f9a61c0b2d4 loaded`.

### The runtime's side

*   **R-24.** A domain's contract declares the request, the result type and the `output` names it accepts. The
    domain crate turns `value` into the contract's type, drops every row that does not fit and never keeps more than
    20. The shell checks a value's generic shape (R-17) and never decides what a posting is. A script whose `output`
    the contract does not list is refused by the runtime with `invalid`. The runtime returns the shell's refusal of
    its ask unchanged: code, `retryable` and detail; the shell does not rely on that (R-27b). Two outcomes are
    refusals and never an empty list:

    | The value | The runtime answers |
    |---|---|
    | `seen` is 0 | `not_found`, detail "no posting link was found on the open page: it may be signed out, still loading, or show no result" |
    | `seen` is above 0 and no row fits | `internal`, not retryable, detail `script.nothing_read` |

*   **R-25.** The donors' output schema files are not carried into the first cut. The contract's Rust type is the
    schema, and the manifest's `output` is the name that binds a script to it, as the umbrella asks ("by the schema's
    name", the earlier umbrella design).

### Lumi

*   **R-26.** A read through a script is offered to Lumi as a tool of the domain, built from the registry like the
    two that exist (`registry.rs`, `tools.rs`). Its class is `read`. The shell sets it; a pack cannot ask for more
    (the earlier umbrella design).
*   **R-27.** One cleaning for the model, and it is the library's. Every domain tool is declared untrusted by the
    shell (`src-tauri/src/tools.rs:249`); `ToolEntry` has no switch for it (`registry.rs:18-41`). The library then
    strips the invisible characters of R-02.91 from every string, wraps each non-empty string in the envelope of
    R-02.90, writes the sentence of R-02.92 in the first envelope, and labels the turn
    (`shared/specs/lumi/core/rust/tools/src/dispatch.rs:535-548` and `468-470`, `outside.rs:153-181`). That runs in
    the shell, on what the runtime answered, so a runtime cannot go around it. The shell adds, in the read closure
    of `tools.rs` (lines 244-248), for every domain tool, in this order:
    1.  the control-character pass of R-18 on the runtime's answer, **before** both `reading(...)` (line 246) and
        `ReadOutput::new` (line 247), so neither copy holds a control character;
    2.  for the copy that becomes the reading list, which goes to the person and never passes the fence: the
        library's invisible set (`lumi::tools::outside::is_invisible`, `outside.rs:33`) is removed from every
        string, so a bidirectional override cannot reorder what the list shows. The model's copy is left unstripped,
        so the library's own count stays whole;
    3.  for a script tool, `.hidden_text_removed(n)` with the `hidden` count of the run facts (R-29), which the
        library accepts (`tools/src/catalogue.rs:78`) and reports as hidden paragraphs;
    4.  (added after the as-built reading, B-45) the count per kind of what the fence takes out of this result:
        the library's own `fence` run on a copy (`outside.rs:153-181`), because the library hands its step recorder
        no removed count (`host/src/presence.rs:129`). The shell keeps `{"hidden_text", "invisible_characters"}`
        with the step (R-29) and says it to the person in fixed words that name the tool's label, the kind and the
        count, never the content (the Lumi specification, R-02.94): in the answer of `/tools call` (member
        `notices`) and under the step's line in `/history`. Beside the step in the panel during a turn it is not
        said: the library's panel gives the host no place for it (B-45).

    What the library's set leaves out is Q-7, not a rule of this host.
*   **R-27b.** A refusal's detail is never a runtime's text. Today `tool_error` (`tools.rs:162-164`) hands the model
    the runtime's `detail` as it came, and the library puts it in the turn with no fence and no label
    (`dispatch.rs:257-282`). That is a defect of every domain tool, the two that exist included, and this cut closes
    it for all of them. The detail the model and `/tools call` get is, in order: the detail the shell itself made
    for that correlation id (the pack host's refusal of the ask, kept beside the run facts; or `route`'s own
    refusals); else, for a script tool, one of R-24's two fixed details when the runtime's detail equals it
    exactly; else one fixed sentence per code, written in `tools.rs` ("the request was refused: `<code>`"). The
    runtime's own detail goes to the shell's log line only when it is one of the fixed ones. A test sends a refusal
    whose detail holds a sentence addressed to the assistant, through `saved_postings_list` and through the new
    tool, and finds it in neither the turn's error nor `/tools call`'s answer.
*   **R-27a.** The result fits the library's 32,000 bytes per tool (`tools/src/limits.rs:12`), counted after the
    envelopes (`dispatch.rs:549-553`). Casement declares no other cap. What each layer bounds: the script cuts as
    it reads (an honest page's result is small before it crosses); the shell's R-17 bounds what crosses into the
    shell's memory, generically (20 rows of 8 strings of 160 bytes, which fenced could reach about 80,000 bytes and
    would not fit); the domain's R-24 imposes the typed bounds below, and it is those that make the result fit. If
    a runtime did not, the library cuts rows from the end (`fit.rs`), which is safe. The bounds:

    | Bound | Value |
    |---|---|
    | rows | 20 |
    | `title` | 160 bytes of UTF-8, cut at a character boundary |
    | `company`, `place` | 100 bytes each |
    | `url` | `https://www.linkedin.com/jobs/view/<1 to 20 digits>/`, at most 56 bytes |

    The arithmetic, worst case. One envelope adds 171 bytes in compact JSON (the two marks, 26 and 24 bytes; the two
    sentences, 73 and 41; one space; three line breaks at two bytes each; `outside.rs:21-30, 91-99`). A row has four
    strings: 4 x 171 = 684. Its keys and punctuation: 45. Its address: 56 (51 until draft 5, which lets an id have 20 digits). Its three texts hold at most 360 bytes;
    a `"` or `\` doubles when written as JSON and a copied closing mark grows by one byte in 24, so at most
    360 x 2.1 = 756. A row is at most 684 + 45 + 56 + 756 = 1,541 bytes; twenty are 30,820, plus 19 commas between
    them. The members around them (`postings`, `total`, `dropped`, `total_items`, `returned_items`) and the removal
    sentence in the first envelope are under 300. Total at most 31,120, under 32,000. The count of 171 is this document's reading of the constants;
    a test asks the library (`result_size`, `tools/src/fit.rs`) with a worst-case result and is the authority.
*   **R-28.** Calls stay serial, as R-22.60 leaves them. The step's id is the correlation id (`tools.rs`, `route`).

### History, logs and the shell's own window

*   **R-29.** Run facts, and who holds them. `ToolEntry` (`registry.rs:18-41`) gains
    `script: Option<(&'static str, &'static str)>`, the one pack and script a tool reads. The life of an id:
    1.  `route` (`tools.rs:119`), after the broker admits the id and before the request is sent, calls
        `PackHost::expect(corr, domain, tool.script)` for a script tool. That is the binding R-10 step 3 checks;
    2.  the pack host, on admitting a run (R-10), writes the facts it knows under the id: pack id, version, the
        first 12 characters of the hash, script name. When the run ends it adds the outcome: for a checked value,
        `seen`, `rows` (the length the shell counted), `hidden`, `bytes`; for a failed run (`deadline`, `conflict`,
        `script.*`), the code and the fixed detail, and `bytes` when a value arrived. One admitted run per id;
    3.  when the call ends, on every path including a panic (the guard that already gives back the holder and the
        id, `tools.rs:140`), `route` calls `PackHost::take(corr)`, which removes and returns the facts, and
        `route` returns them beside the answer. Nothing outlives the id: facts nobody takes do not exist.

    They are the shell's own; none comes from the runtime. Three consequences:
    *   an `Ok` answer of a script tool whose facts hold no checked value (the runtime answered without asking, or
        its run failed) is replaced by `internal`, not retryable, `script.not_run`;
    *   the step's counts become
        `{"found", "read", "outcomes"?, "script": {"pack", "version", "hash", "name", "seen", "rows", "dropped", "hidden", "bytes"}}`
        on success, where `found` is `seen`, `read` is the number of items in the result the shell counted, and
        `dropped` is `rows` minus `read`; when the read removed anything, the counts also hold
        `"removed": {"hidden_text", "invisible_characters"}` (R-27 step 4), numbers only. The closure leaves both
        members in the one slot (`history::left`) and the recorder merges them (`history::with_members`);
    *   a failed step of an admitted run keeps its code as today and gains
        `{"script": {"pack", "version", "hash", "name", "bytes"?}}` in its counts, which are null today for a failed
        step (`tools.rs:359`, `history.rs:398`; the test at `page_host.rs:340` pins a P5a step and does not change).
        A refusal before admission (steps 1 to 9) writes no `script` member: nothing ran.

    The step never holds the page's address, a title, a row or any other value from the page. No log line holds
    them either. The signatures that change, so the facts have a path:

    ```rust
    // tools.rs
    pub(crate) struct Answered { pub result: Result<Value, ErrorBody>, pub script: Option<pack_host::Facts> }
    pub(crate) fn route(domains: &Domains, broker: &Broker, runtimes: &dyn Runtimes, packs: &PackHost,
                        name: &str, args: &Value, corr: &str) -> Answered;
    pub(crate) type Call = Rc<dyn Fn(&str, &Value) -> Answered>;
    pub(crate) fn call_by_hand(history: &History, domains: &Domains, broker: &Broker, runtimes: &dyn Runtimes,
                               packs: &PackHost, name: &str, args: &Value) -> Result<Value, String>;
    ```

    `call_by_hand` writes the `script` member where it writes the counts (`tools.rs:347-348`) and where it ends a
    failed step (`:359`). In a turn, the read closure (`tools.rs:244-248`) gets `Answered` from `call`, uses
    `script.hidden` for R-27 step 3, and puts the facts in a slot the recorder reads when it ends that step: a
    `Rc<RefCell<Option<pack_host::Facts>>>` created beside `running_step` (`history.rs:352`) and handed to both the
    closure and the `Recorder`. The closure fills it before it returns; the library calls the recorder's `end` for
    that step after the tool returned (calls are serial, R-28), and `end` (`history.rs:390-404`) takes the slot and
    merges the member, for a done and for a failed step.
*   **R-29a.** The pack host is one value, shared:

    ```rust
    // pack_host.rs
    pub(crate) struct PackHost {
        packs: packs::Table,                 // loaded and guarded at start (R-6)
        applications: Vec<Named>,            // (application id, domain, pack ids): from `apps::APPS` in the application
        ledger: Mutex<site_ledger::Ledger>,  // R-20
        tabs: Mutex<HashMap<u32, Pending>>,  // R-15, R-16: the pending run of each tab
        runs: Mutex<HashMap<String, Expected>>, // R-29: by correlation id
    }
    pub(crate) struct Named { pub application: &'static str, pub domain: &'static str, pub packs: &'static [&'static str] }
    impl PackHost {
        pub(crate) fn new(packs: packs::Table, applications: Vec<Named>) -> Self;
        pub(crate) fn expect(&self, corr: &str, domain: &str, script: Option<(&'static str, &'static str)>);
        pub(crate) fn take(&self, corr: &str) -> Option<Facts>;
        /// The page-load hook's `Started`, and a tab's close.
        pub(crate) fn left(&self, tab: u32);
    }
    /// The `script` ask (R-9 to R-19).
    pub(crate) fn answer(host: &PackHost, broker: &Broker, pages: &dyn Pages, domain: &str, frame: &Envelope)
        -> Result<Value, ErrorBody>;
    ```

    It is built once in `lib.rs` as an `Arc<PackHost>`, cloned into the `answer_with` closure (`lib.rs:479-480`) and
    put in Tauri's managed state (`app.manage`), where `tabs.rs` (the hook and `tab_close`), the `tools_call`
    command and the engine's `call` closure find it. `page_host::asked` becomes
    `asked(domains, broker, pages, packs: &PackHost, domain, frame)`. Applications and packs are parameters of
    `new`, never read from the static `apps::APPS` inside `answer` (as `page_host::answer` does at
    `page_host.rs:127`), so a test builds a host with another domain's application and with two applications in one
    domain (A-5). No lock is held across the wait on a webview.
*   **R-30.** The ledger holds a time per profile and script. It holds no address.
*   **R-31.** A value that came from a script is drawn in the shell's own webview as text only: set with
    `textContent` or an equivalent that never parses markup. A posting's address is shown as text; when it is made a
    link, it opens in the Job Search tab and only after the domain's rewrite (R-24). This binds the answer of
    `/tools call` and the reading list. `src/tools.ts` only returns a string; the panel of the library draws it, and
    how it draws a host command's text is not read here, so the rule is checked in the running application (A-16b).

## IPC, in one table

| Direction | Name | Body | Answer | Codes |
|---|---|---|---|---|
| shell to runtime `jobs` | `page.postings.listed` | `{}` | `{"postings": [{"title", "company", "place", "url"}], "total", "dropped"}`, and no member that says a read was cut. **The envelope is the shell's (rev 008).** The members of R-02.95 (`total_items`, `returned_items`, `truncated`, `omitted`, `continuation_token`) are written by the shell and by no runtime: one a runtime sent is removed. For this tool the shell counts the cut from the facts of the run it admitted (R-29) and the tool's declared cap of 20: when the rows it counted filled the cap and the run saw more postings than rows, `truncated: true` and `omitted` = `seen` minus `rows`, with no `continuation_token`; `total` and `total_items` are the run's `seen`, never less than the items returned. For a tool with no script the declared total stays only while it is a count no smaller than the items returned (else it is the number returned), and only the cursor member its contract declares makes a next page (the review of 2026-11-22: a runtime that is wrong or taken over could say `beyond: 999` of a whole read; B-45, B-47) | `invalid`, `not_found`, `internal` (R-24), and the ask's refusal unchanged; the shell then applies R-27b and R-29 (`script.not_run`) |
| runtime to shell | `script` | `{"pack", "script", "application"?}` | R-11 | `unauthorized`, `unrecorded`, `invalid`, `not_found`, `busy`, `deadline`, `conflict`, `internal` |

In the answer, `total` is `seen`; `postings` are the rows the domain kept, at most 20; `dropped` is the rows the
script returned minus the rows kept; `place` is always present and is an empty string when the card gives none. There
is no `page` member.

No code is added to the envelope's closed list (`crates/ipc/src/lib.rs:83-95`). What the model receives is what
`tool_code` and `tool_error` do today (`tools.rs:152-164`); the first cut changes no row of codes, and changes the
detail of every row (R-27b):

| Envelope code | Model code | `retryable` | Changed by P5b-1 |
|---|---|---|---|
| `not_found` | `not_found` | dropped | no |
| `invalid` | `invalid_arguments` | dropped | no |
| `unrecorded` | `presence.step_unrecorded` | dropped | no |
| `unauthorized` | `host.unauthorized` | dropped | no |
| `busy` | `host.busy` | dropped | no |
| `deadline` | `host.deadline` | dropped | no |
| `conflict` | `host.conflict` | dropped | no |
| `internal` | `host.internal` | dropped | no |

`retryable` does not reach the model: `tool_error` passes the code and the detail. The fixed details of R-10, R-15,
R-17 and R-24, forwarded by R-27b because the shell made them or because they are R-24's two, are therefore what
tells the model whether asking again can help. A-13 asserts on the code and the detail together.

## The first cut (P5b-1)

*   **Pack** `linkedin-jobs`, version `0.2.0` (0.1.0 knew one form of a posting's link and found none on the real
    page; see step 2). `match`: `https://www.linkedin.com/jobs/`,
    `https://www.linkedin.com/jobs/search/*`, `https://www.linkedin.com/jobs/collections/*`,
    `https://www.linkedin.com/jobs/search-results` and `https://www.linkedin.com/jobs/search-results/*`. One
    extractor, `listing`, `output` `jobs.listing`, limits 4,000 ms, 20,000 bytes, 2,000 ms. One module,
    `lib/cards.js`. The last two patterns were added in draft 5 for one reason: the probe of R-17a, run on the
    operator's jobs home on 2026-11-22, showed that the links of its cards lead to `/jobs/search-results/`, so that
    is the list page a person is on after following one. That page itself is not observed. `/jobs` with no final
    `/` still does not match and is not observed.
*   **Script.** New text, written for this pack; the idea is the earlier job-search application's shared search reader:
    a result is found by what a site cannot hide, the link to the posting.
    That application's own LinkedIn pack has no listing reader. The algorithm:
    1.  Start at `document.body` and walk its elements in reading order through `children`, visiting at most 6,000.
        When the cap is reached the walk stops and the script goes on with what it found: it does not fail, and
        `seen` then counts only the links met. An element is **skipped, with its whole subtree**, when it is a
        `script`, `style`, `noscript`, `template` or `svg` (these never add to `hidden`), or when it is **not
        rendered**: its computed `display` is `none`, its computed `visibility` is `hidden` or `collapse`,
        `getAttribute("hidden")` is not null, or it is the visually-hidden pattern (computed `position` `absolute`
        or `fixed`, with a computed width or height of at most `1px`). A text node is **rendered** only when no
        ancestor up to `body` is skipped; because a skipped subtree is never entered, a plain child of a hidden
        parent is never read and never counted on its own.
    2.  A **posting link** is an `a` element whose own `href` property (the browser resolves it; the page's address
        is never read) is `https`, host `www.linkedin.com`, no port and no user name, and names a posting in one of
        two forms: (a) its path is `/jobs/view/<1 to 20 digits>`, alone or followed by `/` and anything; or (b) its
        path is under `/jobs/` and its query has the key `currentJobId` holding 1 to 20 digits and nothing else.
        Form (b) was added in draft 5 from evidence: on 2026-11-22 the probe of R-17a, on the operator's jobs home
        with five cards on screen, counted 47 links, 22 under `/jobs`, 14 with `currentJobId` (path shape
        `/jobs/search-results/`) and none of form (a). The posting's id is those digits; of the query only that
        one key is read, through `URL` and `searchParams`, and nothing else of it is kept. The address returned is
        always built by the script as `https://www.linkedin.com/jobs/view/<digits>/`, never the page's own `href`
        (PROPOSED, D-6); the domain accepts only that exact form. Several links can name one posting (a logo, a
        title, a button): `seen` counts the distinct ids, and a posting makes at most one row. The probe's
        `posting` count is of links of either form.
    3.  The **card** of a link is the largest ancestor of the link, at most 6 levels up and below `body` and
        `main`, that holds no other posting and at most 700 characters of rendered text. A climb that stops at an
        element holding a second posting ended **beside** another card, which is how a card of a list ends. For
        each posting (at most the first 40 met, and at most 6 links of each), the link that makes the row is the
        first whose climb ended beside another card, else the first: a page with one posting selected can repeat
        its id in links that are not its card (a menu above the list, the pages below it, the detail pane), and
        those end at a bound, not beside a card. Rows are in the reading order of the links that made them, until
        20 rows.
    4.  The card's **lines** are its rendered text nodes in order, each with runs of white space (line breaks
        included) collapsed to one space and trimmed; an empty line is dropped. Other control characters are left
        as the page gave them (the shell's pass is R-18). The title is the rendered text of the first heading (`h1`
        to `h6`) in the card; without a heading, the first line of the first link to the posting, in the card,
        that shows text (a logo's link shows none; one link can wrap the whole card, whose first line is then
        taken; a title repeated for a screen reader in a not-rendered element is skipped by step 1 and counted in
        `hidden`). The `aria-label` is not read: it is text the page does not draw. A row with no title is not
        returned. The company is the first other line of 2 to 120 characters
        that is not the title. The place (rev 006) is the first line after the company, of at most 120 characters
        and not the title, that **names a place**: it holds a comma and no digit ("Lisbon, Portugal"; a pay line
        such as "R$ 10.000,00" holds digits), or it holds one of the workplace words as a whole word, in any case:
        `remote`, `hybrid`, `on-site`, `onsite`, `remoto`, `remota`, `hibrido`, `híbrido`, `presencial`,
        `a distancia` ("Brazil (Remote)", "Remoto"). A line between the company and the place that names none (a
        badge such as "Promoted", a count of connections, the posting's age) is passed over, not taken. No such
        line (rev 008; the review of 2026-11-22 named "United States" and "San Francisco Bay Area", which hold
        neither a comma nor a workplace word): the place is the line **directly after the company** when that line
        is not the title, holds no digit, is at most 60 bytes of UTF-8 and is not, alone and in any case, one of
        `promoted`, `promovido`, `patrocinado`, `promocionado`, `anuncio` (the words the earlier job-search application
        knows an advertisement's mark by; the earlier applications hold no list of the badges of
        a jobs card); otherwise an empty string. Only that one line is tried: a later line is never guessed. The rule is the donor's, not a new one: the earlier job-search application
        takes a line for a place when it holds a comma or one of these words,
        and its extractor lists the same workplace words; "no digit" and `remota` are added here. It names
        places by what the line holds and never excludes a list of badges, because the badges of the real page are
        not known (see "Not verified"). Seen on the operator's machine on 2026-11-22: with the rule of rev 005
        (a comma), a real card whose place was a country and "(Remote)" came back with an empty place.
    5.  `hidden` is the number of not-rendered elements holding text that were skipped **inside the cards of the
        returned rows**, each skipped subtree counted once. Hidden text elsewhere on the page is not counted: the
        result would otherwise say on every read that text was removed from rows that lost none.
    6.  Each text is cut to its bound of R-27a at a character boundary. The script returns one object literal,
        `{"rows": [{"title", "company", "place", "url"}], "seen": n, "hidden": n}`.

    The script contains no construct of R-5's table. All it reads of the page: `document.body`, `children`,
    `childNodes`, `nodeType`, `nodeValue`, `tagName`, `parentElement`, an anchor's `href`, `getAttribute("hidden")`
    and `getComputedStyle`. It uses `URL` to parse an anchor's address (its `searchParams` for the one key
    `currentJobId`) and `TextEncoder` to count bytes.
*   **Contract** (`contracts/jobs/src/lib.rs`): constants `PAGE_LISTED = "page.postings.listed"` (the request),
    `PAGE_LISTED_TOOL = "job_search_listed_postings"`, `LISTED_POSTING_KIND = "listed-posting"`,
    `LISTING_OUTPUT = "jobs.listing"` (the one accepted output), `LISTING_PACK = "linkedin-jobs"`,
    `LISTING_SCRIPT = "listing"`; types
    `ListedPosting { title: String, company: String, place: String, url: String }` and
    `ListedPostings { postings: Vec<ListedPosting>, total: u64, dropped: u64 }`; `SHELL_ASKS` becomes
    `["store", "page", "script"]` (line 30); a `tool_parameters` arm returning `{}` (lines 135-145; without the arm
    the tool vanishes from the registry, `registry.rs:84`); and a `TOOLS` row, every member of `ToolDeclaration`
    (lines 47-76):

    | Member | Value |
    |---|---|
    | name, request | `PAGE_LISTED_TOOL`, `PAGE_LISTED` |
    | write | `false` (class `read`) |
    | description | "Lists the job postings shown on the page that is open in Job Search: title, company, place and link of each, at most 20. Takes no argument. It reads the open page as it is; it does not search, scroll or open anything. It is refused when no jobs page is open." |
    | kinds, item fields | `[LISTED_POSTING_KIND]`; `title`, `company`, `place`, `url` |
    | `items`, `total`, `cursor` | `"postings"`, `"total"`, `None` (not paged) |
    | `reads_store` | `false` |
    | label | "Reading the postings listed in Job Search" / "Lendo as vagas listadas na Busca de Vagas" |
    | listing | "Postings listed on the page open in Job Search: {returned} of {found}" / "Vagas listadas na página aberta na Busca de Vagas: {returned} de {found}" |

    The Portuguese name of the application is "Busca de Vagas", as the two tools that exist say it (lines 101-123).

*   **Domain** (`domains/jobs/src/lib.rs`): an arm for `page.postings.listed` in `request` (lines 24-30; without
    it the request is `unsupported`); the handler asks `script` with `{"pack": "linkedin-jobs", "script":
    "listing"}`, refuses an `output` other than `jobs.listing`, keeps a row only when title and company are not
    empty and the address is exactly `https://www.linkedin.com/jobs/view/<1 to 20 digits>/`, cuts to the bounds of
    R-27a, keeps at most 20, and answers by R-24.
*   **Shell**, every file the cut touches:

    | File | Change |
    |---|---|
    | `crates/packs/` (new) | R-1 to R-8, R-17, R-18: types, loader, guard, patterns, composition, result checks; the folder test of R-2a |
    | `packs/linkedin-jobs/` (new) | `pack.json`, `extract/listing.js`, `lib/cards.js`, and nothing else |
    | `packs-tests/linkedin-jobs/` (new) | `composed/listing.js`, `fixtures/listing.html`, `fixtures/listing.expected.json`, `listing.test.ts` |
    | `.gitattributes` (new) | `packs/** text eol=lf`, `packs-tests/** text eol=lf` |
    | `Cargo.toml` (workspace), `src-tauri/Cargo.toml` | the member and the shell's dependency on `packs` |
    | `src-tauri/src/pack_host.rs` (new) | R-9 to R-19, R-29, R-29a: the `script` ask, pending runs, run facts by correlation id |
    | `src-tauri/src/site_ledger.rs` (new) | R-20, R-21 |
    | `src-tauri/src/page_host.rs` | `asked` (lines 93-103) takes `packs: &PackHost` and gains the arm `SCRIPT => pack_host::answer(packs, broker, pages, domain, frame)`; the `Pages` trait (line 52) gains the three functions below |
    | `src-tauri/src/tabs.rs` | `Tab` (line 33) gains the order in which it was last active; a function beside `page_of` (169-176) that returns the matching tabs' webviews with their ids, most recently active first; the page-load hook (241-244) calls `PackHost::left(id)` when `payload.event()` is `Started` and only then; `tab_close` (342-365) calls it too |
    | `src-tauri/src/apps.rs` | `App.packs` |
    | `src-tauri/src/registry.rs` | `ToolEntry.script`; the `jobs()` entry fills it from the contract's `LISTING_PACK` and `LISTING_SCRIPT` |
    | `src-tauri/src/tools.rs` | R-29's signatures; R-27's three steps in the read closure (244-248); R-27b in `tool_error` (162-164) and in `call_by_hand`'s refusal text; the `script` member in `call_by_hand` (347-348, 359); a command `packs_list` |
    | `src-tauri/src/history.rs` | the slot beside `running_step` (352); `end` merges the `script` member (390-404) |
    | `src-tauri/src/engine.rs` | the `call` closure passes the pack host to `route` and returns `Answered` |
    | `src-tauri/src/lib.rs` | the `Arc<PackHost>` built from the pack table and `apps::APPS`, cloned into `answer_with` (479-480) and managed; `packs_list` registered beside `tools_list` (436-437) |
    | `crates/ipc/src/runtime.rs` | `SCRIPT` |
    | `crates/ipc/tests/architecture.rs` | R-3's rows; `ONE_DOOR` (line 146) gains `("SCRIPT", &["page_host.rs", "pack_host.rs"])` |
    | `src/packs.ts` (new), `src/lumi.tsx` | the command `/packs`, registered as `/tools` is (`src/lumi.tsx:15`) |
    | `src/history.ts` | `/history` shows the `script` member of a step's counts (A-14) |
    | `src/tools.ts` | already returns `title`, `company`, `place`, `url` in its text (lines 16, 37); `line` and `shown` are exported for A-16 |
    | `package.json`, `pnpm-lock.yaml`, `vitest.config.ts` (new), `tsconfig.json`, `.github/workflows/ci.yml` | the harness, below |

    The `Pages` trait's new functions (the stub used in tests implements them with no webview):

    ```rust
    /// The tabs of `applications` that show a page, most recently active first, each with its live address.
    /// A tab whose address cannot be read is left out.
    fn shown(&self, applications: &[&'static str]) -> Vec<(u32, url::Url)>;
    /// Evaluates `text` in that tab; `done` gets the callback's text whenever it arrives.
    /// `Err(Read::Unreadable)` (the variant that exists, `page_host.rs:48`) when the webview refuses or is gone.
    fn evaluate(&self, tab: u32, text: &str, done: Box<dyn Fn(String) + Send + 'static>) -> Result<(), Read>;
    /// The tab's live address now; `None` when the tab is closed or its address cannot be read.
    fn address(&self, tab: u32) -> Option<url::Url>;
    ```

    Tauri's `eval_with_callback` takes an `Fn(String) + Send + 'static`, so `done` is an `Fn`. The pack host builds
    it over a `Mutex<Option<Sender<String>>>`: the first call takes the sender and sends; a second call finds
    `None` and is ignored. The wait, the pending runs, the second read of the address and the ledger are the pack
    host's own, so every rule of R-10 and R-13 to R-19 is tested against the stub.
*   **Tests that pin today's lists and change with the cut:** `contracts/jobs/src/lib.rs:265` and `:282`;
    `src-tauri/src/tools.rs:626`, `:639`, `:641`, and the rendered declarations at `:670-675`, which gain a third
    entry with no parameter.
*   **The script's test harness.** `vitest` with `jsdom`, as dev dependencies of the front end, at the versions the
    library's own packages already use: `vitest` `^3.2.4` and `jsdom` `^26.0.0`
    (`shared/specs/lumi/core/web/lumi/package.json:25, 29`), plus `@types/jsdom` `^21.1.7`. That they install
    beside Vite `^7.0.0` (`package.json:25`) is to be confirmed at install; if not, the slice says so before
    choosing others. They are added with `pnpm add -D`, which regenerates `pnpm-lock.yaml`; the lock file is
    committed, because CI installs with `--frozen-lockfile` (`.github/workflows/ci.yml:35`). `package.json` gains
    `"test": "vitest run"`. A new `vitest.config.ts` at the root, which does not import `vite.config.ts`, sets
    `environment: "jsdom"` and `include: ["packs-tests/**/*.test.ts", "src/**/*.test.ts"]`, so the library's tests
    under `shared/` are not collected, and repeats only the three aliases of `vite.config.ts` that `src/` needs.
    `tsconfig.json`'s `include` gains `packs-tests`, so `pnpm build` type-checks the pack's test too. CI gains
    `pnpm test` after `pnpm build:watchers` (`ci.yml:38`).

    A Rust test of `crates/packs` asserts that the composed text of each script equals the checked-in file
    `packs-tests/<pack>/composed/<script>.js`, so that file is exactly what the shell evaluates. The front-end test
    `packs-tests/linkedin-jobs/listing.test.ts` loads that file, evaluates it in the document made from
    `fixtures/listing.html`, and compares the value with `fixtures/listing.expected.json`. The fixture is hand-made
    and holds no personal data. It holds: three ordinary cards; a card whose title is
    `<img src=x onerror=alert(1)>` written as text; a card with a span hidden by an inline `display:none` and one
    by the 1-pixel pattern; a card with a `display:none` parent that holds a plain child span with text (one
    hidden, not two, and the child's text not read); a hidden element with text outside every card (not counted);
    a card whose company holds a line break and U+001B; a card whose link goes to
    `https://www.linkedin.com.evil.test/jobs/view/1/`; two links to one posting. Hiding is declared with inline
    styles, which `jsdom` is expected to report through `getComputedStyle` (not verified).
*   **Observable with no AI:** open Job Search on the jobs page, then `/tools call job_search_listed_postings`.

## Acceptance cases

| # | Case | Needs |
|---|---|---|
| A-1 | Every compiled-in pack loads and passes the guard; the composed text equals the checked-in file, also when the source files are given with CRLF; `packs/` on disk holds exactly the table's packs and files (R-2a) | tests |
| A-2 | For every construct of R-5's table, a script file holding it refuses its pack, and the refusal names file, construct and line (table-driven); each Assign construct is tried with `=`, `+=`, `\|\|=` and `++`; `function` does not trip `Function`. Falsified once: one rule is removed, its case fails, the rule is put back | tests |
| A-3 | A manifest with an unknown member, with `routes`, with two modules, or naming a file the table lacks is refused. A pattern with a `*` in the host, a user name, a port (`:443` and `:8443`), a query, `http`, or a `*` that is not last refuses the pack | tests |
| A-4 | `casement-worker`'s dependency closure does not contain `packs` | tests (`architecture.rs`) |
| A-5 | The `script` ask, against the stub and a host built with injected applications: a pack of another domain's application is `unauthorized`; with two applications of one domain of which one names the pack, naming the other is `unauthorized`; a correlation id of another domain is `unauthorized`; none is `unrecorded`; an id of a call of a tool that names no script, or another script, is `unauthorized`; a second ask under one id is `unauthorized`; an extra member is `invalid`; an unknown script is `not_found` | tests |
| A-6 | Addresses, against the stub: `https://www.linkedin.com.evil.test/jobs/`, `https://user@www.linkedin.com/jobs/`, `https://www.linkedin.com:8443/jobs/` and `https://www.linkedin.com/jobsx/` are `not_found`; `https://www.linkedin.com/jobs/?currentJobId=1` matches. With two matching tabs the active one is read; with neither active, the one active most recently. A value that arrives after the tab's `Started`, with the tab back on the same address, is `conflict`; so is one whose address differs only in its query | tests |
| A-7 | Results, against the stub: over the size bound, not JSON, an empty string, too deep, a missing `seen`, 21 rows, an unknown shape of row, a 161-byte string are each dropped with their fixed detail; `{"failed":true}` is `script.failed`; a second callback is ignored; a control character in a string becomes a space in the model's copy and in the reading list; U+202E is gone from the reading list and still in the model's copy before the fence | tests |
| A-7b | Refusals (R-27b, R-29): a runtime's refusal whose detail holds a sentence addressed to the assistant reaches neither the turn's error nor `/tools call`, for `saved_postings_list` and for the new tool; the pack host's own fixed detail does; an `Ok` answer of the script tool with no run is `internal`, `script.not_run`; after the call ends, `take` returns nothing for that id; a failed admitted run leaves the `script` member in its step | tests |
| A-8 | Pacing, against the stub: a second run inside `min_interval_ms` is `busy` with the interval's detail and the time left; a run that ended `deadline` counts for the interval; a request for a tab whose run is inside its deadline is `busy` with the tab's detail and evaluates nothing; a request for a tab whose run passed its deadline is `internal`, `script.page_stalled`, and evaluates nothing; the late value clears it; `Started` clears it and `Finished` does not | tests |
| A-9 | The script on the fixture returns the expected rows: the markup title as text, no hidden element's text, `hidden` 3 (two spans and the hidden parent, each once; the element outside the cards not counted), the look-alike link not a posting, one row for the doubled posting, the company's line break collapsed to a space and its U+001B kept (the shell's pass is A-7's). Evaluated twice in one document, it leaves no property on `window` that was not there before | tests (`vitest`) |
| A-10 | Worst case: a 20-row result at every bound, with quotes throughout, measured with the library's `result_size` as untrusted, is at most 32,000 bytes | tests |
| A-11 | The domain: `seen` 0 answers `not_found` with R-24's detail; `seen` 3 with no fitting row answers `internal`, `script.nothing_read`; a 21st row is not kept; an address outside the exact form is dropped and counted | tests |
| A-12 | With the jobs page open in Job Search and signed in, `/tools call job_search_listed_postings` returns at least one posting, and every returned row's title, company and posting id are those of a card present in the page at that time. The step's `bytes` is noted beside the rows' own size, which shows how WebView2 escapes | running app, operator's machine, desktop-hand capture (the capture shows private postings: personal data) |
| A-13 | With no Job Search tab, or with the tab on a page outside `match`, the same call answers `not_found`, "no page this pack reads is open". With the tab on LinkedIn's signed-out jobs page, it answers `not_found` with R-24's detail or returns the public rows; which of the two is recorded, and it is never "found 0, read 0" presented as success | running app; the signed-out half needs the operator to sign out of that profile, and is skipped unless he does |
| A-14 | The step of A-12, read with `/history`, shows found, read and the `script` member (pack, version, hash, name, counts), and no title, company or address. `/packs` shows the same hash | running app |
| A-15 | The runtime stays up through A-12 (restarts 0), also when the call is repeated within two seconds and answers `host.busy` with one of the two fixed details | running app |
| A-16 | `src/tools.ts`: with `@tauri-apps/api/core` mocked (`vi.mock`, `invoke` returning a result whose title is `<img src=x onerror=alert(1)>`), the text `toolsCommand` returns holds that title character for character, and `line` adds no markup of its own | tests (`vitest`, `src/tools.test.ts`) |
| A-16b | In the panel, a posting whose title holds markup is seen as that text, and no element it names exists in the shell's document. It needs such a title on the page: seen only if one of the listed postings has one, else recorded as not exercised | running app |
| A-17 | In a turn, the model calls the tool and answers from it; the turn is labelled untrusted | a paid turn, on the operator's word |

A-1 to A-11 and A-16 are author-written tests: they say the code does what its author meant, nothing more. A-12 to
A-15 are the done-signal of the slice. A-17 is not needed to deliver P5b-1.

## Alternatives Considered

*   **A. The runtime sends the script's text.** The domain crate would hold its own readers, and a new site would need
    no change in the shell. Rejected: a runtime that is wrong or taken over then runs any text in a signed-in page.
*   **B. Packs read from a folder at run time, now.** This is what the umbrella promises (G3 there). Cost: any
    process of the user changes what runs in a signed-in profile, and the guard is a text scan. Not rejected:
    postponed, as D-1, behind a decision the operator has not made.
*   **C. The shell validates rows against a JSON Schema file from the pack.** One place for validation, and the pack
    stays self-describing. Cost: a schema engine in the shell, and the shell deciding what a posting is, which the
    architecture gives to the domain. Postponed until a pack arrives from outside the repository.
*   **D. No pack: a fixed script per domain, written in the shell.** Smaller. Rejected: the three donors already share
    a format, and P6, P8 and P9 each bring more sites.
*   **E. The shell strips invisible characters itself and reports the count** (draft 1's R-18). Rejected: the
    library already strips and counts in the shell; a second pass before it zeroes the library's count, so the
    sentence of R-02.92 is never written, and the library has no input for a count made by the host (Q-8).
*   **F. Fifty rows, as the donor returns.** Rejected: four fenced strings a row cost 684 bytes of envelope, and
    fifty rows pass 32,000 bytes before any text (R-27a). The library would then cut rows from the end on its own.

## Open decisions

| # | Decision | PROPOSED default | Effect of the default | How to undo |
|---|---|---|---|---|
| D-1 | Where a pack's bytes come from | compiled into the shell | CUJ 3 and ST-22's "re-read on change" are not met by P5b; a new site needs a build | a folder loader can feed the same loader, but the guard is a lint and is not enough for it: a folder needs another containment first (for example a signature the shell checks, or a script world the page and the pack do not share), which is its own specification |
| D-2 | The first pack's id and application | `linkedin-jobs`, on `jobs` | the donor's id `linkedin` stays free for the LinkedIn application (`apps.rs:47`, no domain yet) | rename the folder and the id before any data refers to it |
| D-3 | A run that comes too soon | refused with `busy` | the caller decides to ask again; no thread is held | make the answer thread wait up to the interval |
| D-4 | The ledger's memory | in memory only | counts start at zero with the shell; no ceiling per day | persist it in the platform's own store when the first ceiling per day arrives |
| D-5 | A result that is too large or malformed | `internal` with a fixed detail; no new code | the model sees `host.internal` and the detail | add a code to the envelope in a contract version |
| D-6 | The query of a posting's address | dropped, in the script and again in the domain | a posting is named by its id only; tracking values reach neither the store nor the model | keep the address as read (and recompute R-27a) |
| D-7 | The ask's name | `script` | joins `store` and `page` | rename before a second domain uses it |
| D-8 | Where a refused pack is said | `/packs` only | Home says nothing about packs until ST-24 | add a Home line |
| D-9 | Rows per read | 20, with texts of 160, 100 and 100 bytes | a long list is read in part; `total` says how many links were seen | fewer strings per row, or paging by a second script argument |
| D-10 | A tab whose script passed its deadline and has not answered | refused as stalled until the value arrives or the tab navigates or closes | the person reloads the page to read it again | a time after which the pending run is forgotten and the tab is tried again |

## What the donors do that is not carried over

| Donor behaviour | Where | Why not now |
|---|---|---|
| The asynchronous run wrapper: sleep, scroll steps, a state polled by a second evaluation | the earlier job-search application's shared run script | scrolling is page level `adjust`; a synchronous read needs one evaluation |
| Timers and scrolling allowed to a script | `guard.rs` (no rule) | refused by R-5's "Read" rows |
| A script reading the page's address to resolve a link | `search.js`, `jsrAbsolute` | the anchor's own `href` is already resolved; `location` is refused |
| `routes`, `intents`, pack commands, `Opener` (Lumi opens a tab, with pacing) | `pack.rs`, `open.rs` | a machine-started load; it needs the ledger's admission and comes with P6 |
| `components` and the `ready` wait | `pack.rs:90`, `run.rs:36` | a wait is a poll; the first read is of a page the person already sees. R-24's refusals say when nothing was read |
| The `held` detector and the stop states `challenge`, `rate_limited` | `run.rs:45`, `search.js` | they end an unattended run; the first cut has none. ST-41 carries them |
| The other fields of a search row (posted, salary, contract, workplace) | `search.js`, `jsrRow` | each is one more fenced string; R-27a |
| `inject`, the page reader set at document creation | `reader.js`, `pack.rs:353` | Casement's own `page_read` already serves Lumi |
| Self-repair of an extractor from a snapshot, revisions | the earlier Instagram application's mold crate | ST-62, P8 |
| The earlier browser application's operations that press and choose | its plugin module | they change the page; P9, behind cards |
| The earlier Instagram application's unsave script, run by the host outside the pack guard | its release module | a write to a page outside any guard is not a pattern to carry; P8 decides it as a card |
| The twelve other job-board packs, Instagram's pack | `sites/` | P6, P8 |
| Output schema files | `sites/outputs/` | R-25 |

## Questions for the specs session

None of these is decided here. Where the specification has no rule, Casement keeps what this draft proposes and
adapts when one is written.

*   **Q-1.** Is there a rule for a host tool whose result is produced by a script evaluated in a third-party page,
    beyond `untrusted` absent meaning `true` (`spec/19` line 676) and R-02.90 to R-02.94? None was found.
*   **Q-2.** R-02.91 asks a tool that "knows how the source is drawn" to remove text hidden from its reader. The
    first script skips elements that are not rendered and reports the count as hidden paragraphs. Is that what the
    rule asks of a page-reading tool, and must it also raise `hidden_text_found`?
*   **Q-3.** `spec/26` section 25.4 (PROPOSED) asks for the person's authorization per site, account and category
    before Lumi reads by itself. Does a read of the page the person has open, asked for inside a turn, need it too?
*   **Q-4.** Section 25.4 speaks of "the provider's limits of pace". Is the site ledger a Lumi concept with a shape,
    or the host's own?
*   **Q-5.** May the step of a page read hold the site's host name? This draft holds counts and names of pack and
    script only.
*   **Q-6.** For the reading list (R-22.54): is one fixed sentence per locale enough for a tool that reads the open
    page, as for P5a's tool?
*   **Q-7.** The invisible set the library strips (`outside.rs:34-44`: zero-width, bidirectional controls, tag
    characters) leaves the soft hyphen (U+00AD), the line and paragraph separators (U+2028, U+2029), variation
    selectors, the Hangul fillers (U+115F, U+3164) and private-use code points. Are they inside R-02.91? This host
    removes none of them on its own.
*   **Q-8.** The library takes a host's count of hidden paragraphs and no count of characters the host removed. Is
    a host meant to strip nothing itself, as this draft does, or is an input missing?
*   **Q-9.** R-02.94: where does the panel say that text was removed from a result, and from which value does a
    host draw it? Nothing in this host reads the library's removed counts today.
*   **Q-10.** The host replaces control characters in outside strings with a space before the fence. Is that a
    host's freedom, or does it touch R-02.91?

## Where the build differs from this text

Written at rev 006 from the code of `feat/base-start` after the review of the slice. Where a rule above and this
list disagree, the code is as this list says.

*   **The contract has helper functions, not a declaration field.** The tool's script and its fixed details are
    `tool_script(name)` and `tool_fixed_details(name)` in `contracts/jobs/src/lib.rs`, beside `tool_parameters`;
    `ToolDeclaration` gained no member. The registry fills `ToolEntry.script` and `fixed_details` from them.
*   **`Named.profile`.** The pack host's view of an application (`pack_host.rs`, `Named`) carries the application's
    profile beside its id, domain and packs: the ledger of R-21 is keyed by profile.
*   **`Taken { facts, said }`.** `PackHost::take(corr)` returns the run facts and the refusal the shell itself made
    for an ask under that id; `tools::route` uses `said` to tell the shell's own detail from a runtime's (R-27b).
*   **`Pages`.** The three functions have default bodies (no tab, unreadable, no address), so a stub implements
    only what it tests; `shown` returns `(tab, application, address)`, since the profile is found through the
    application.
*   **`Scripted`** (`history.rs`) is `Arc<Mutex<Option<Value>>>`: the slot holds the `script` member as JSON.
*   **R-27b also covers details the supervisor writes.** A refusal the supervisor words (busy, deadline,
    disconnected) is not one of the pack host's or of the contract's fixed details, so it reaches the model as the
    one fixed sentence for its code, as a runtime's own text does.
*   **The hash** is of the composed text without the final line break of the pin file (R-8).
*   **`src/history.ts`** is among the files of the cut (the table above).
*   **Rev 006's four changes**: the opening of R-8, the two reservations of R-10, the Method spellings of R-5 and
    the place rule of step 4, with pack version 0.2.1.
*   **Rev 008's three changes** (the second review, Codex, read-only): the shell's text of R-8 calls nothing of the
    page (`crates/packs/src/lib.rs`, `opening`); the result envelope is the shell's and the listing's cut is counted
    from the run's facts, with `beyond` gone from the contract and the domain (`tools.rs`, `counted` and
    `enveloped`; `ToolDeclaration.cap`); the place falls back to the line directly under the company (step 4), with
    pack version 0.2.2. The counts of a removal notice never came from a runtime: the hidden count is the pack
    host's fact (`pack_host::Facts::hidden`) and the invisible count is the library's `fence` over the result
    (`tools.rs`, `removed`).

## What this document contradicts

*   **The umbrella's G3, CUJ 3 and ST-22** say a site is added by dropping a folder, with no rebuild
    (the earlier umbrella design), and the architecture repeats it (`platform-architecture.md:247-248`).
    R-2 compiles packs in. This is a postponement under D-1, and it means P5b does not close CUJ 3.
*   **ST-24 and ST-26's done-signals** ("a dropped pack is on Home"; "the seventh load in a minute waits") are not
    met by the first cut: it adds no Home entry, starts no load and counts none (R-22).
*   **ST-23's ledger of page loads** is not built by the first cut; only the pacing of script runs is.
*   **The SP-B row** names both ledgers, host jobs and the task runner. This document covers the site ledger only.
*   **The umbrella's "the output schema of each script"** as a file in the pack: R-25 uses the contract's type.
*   **The donors' manifest format 1** allows several modules and 64 KiB of output; this subset allows one module
    and 20,000 bytes.
*   **This draft's own directive** asked for the postings "listed on the open jobs page" from a donor pack. The donor
    has no such reader for LinkedIn, so the script is new work that follows the donor's idea, not a port.

## Not verified

*   Whether WebView2 limits the size of a value returned through `ExecuteScriptWithResult`. `wry` 0.57.3 does not
    (`webview2/mod.rs:1477-1480`).
*   How WebView2 escapes a result's text. If it writes `<` as `<` (six bytes), twenty rows dense in `<` pass
    `max_output_bytes` and end `script.result_too_large`. It fails closed; `jsdom` never shows this encoding; A-12
    records `bytes` so the first real read tells.
*   That `vitest` 3 and `jsdom` 26 install beside Vite 7 in this repository.
*   That `jsdom`'s `getComputedStyle` reports `display`, `visibility`, `position`, `width` and `height` set by an
    inline style. If it does not, the slice says so before changing the hiding rule or the runner.
*   How LinkedIn hides its screen-reader spans (the class it uses and what that class computes to). The 1-pixel rule
    is the common pattern; A-12 is where it meets the real page.
*   The address patterns of LinkedIn's jobs pages were taken from the donor's manifest and from one observed address,
    `https://www.linkedin.com/jobs/`. The search and collections patterns are not observed. `/jobs` with no final
    `/` does not match. `/jobs/search-results` matches since draft 5, from the probe's evidence below; the page at
    that address is itself not observed.
*   **Observed on the operator's machine, 2026-11-22**, signed-in jobs home `https://www.linkedin.com/jobs/`, five
    cards on screen, pack 0.1.0 with the probe (hash `be25b81684df`), `/history` of the run: `walked 781, visited
    1444, anchors 47, under /jobs 22, with currentJobId 14, posting links rendered or not 0, elements with a job-id
    attribute 0, iframes 5, shadow roots 1, buttons 30`; path shapes under `/jobs`: `/jobs/`, `/jobs/preferences/`,
    `/jobs/search-results/`; with `currentJobId`: `/jobs/search-results/`. Read as: a card's link is
    `/jobs/search-results/?currentJobId=<digits>`, the walk was not cut by its cap, and the cards are in the main
    document. This is all that is known of the real markup. Not known: how many links a card has (14 links for an
    unknown number of cards), whether a card has a heading, where its company and place lines stand, and whether
    any link outside the cards carries a `currentJobId`.
*   That a card on the real page is found by the rule of step 3 (one posting, at most 700 characters), and that
    the title, company and place lines of step 4 are the right lines of a real card. Version 0.2.2 has not run on
    the real page. A-12 decides.
*   The fallback of rev 008 on a real card: whether the line directly under the company of a real card with no
    comma and no workplace word is its place, or a badge outside the five words (it would then be taken for the
    place).
*   That WebView2 keeps `window.location`, `origin` and `pathname` unforgeable as the platform says; the opening is
    run only in `jsdom`.
*   The place rule of rev 006 on a real card: which lines stand between the company and the place, whether a badge
    of the real page holds a comma and no digit or a workplace word (it would then be taken for the place), and
    whether a place is ever written with neither a comma nor a workplace word (it would then be empty).
*   The opening of R-8 in WebView2: that `window.location.origin` and `pathname` of the real jobs pages are what
    the patterns expect, and what a page that replaced `window.location`'s getters would make it answer. It is
    run only in `jsdom`. The window between the shell's last check and the evaluation is not reproduced by any
    test: the shell's test hands the marker in by hand, and the script's test moves the document before it runs.
*   That the "beside another card" rule of step 3 picks the list's card on a real page with a posting selected.
    It is proven only on a hand-made fixture; a menu or a pane within six levels of the list would also end beside
    a card.
*   How `src/lumi.tsx` draws the text a host command returns. A-16 checks the string `src/tools.ts` returns; the
    panel's own drawing is the library's, and A-16b is where it is seen.
*   That the library calls the recorder's `end` for a step after the tool's closure returned, which R-29's slot
    relies on. It is read from P4's behaviour (`running_step`), not from the library's source for this draft.
*   The count of 171 bytes per envelope (R-27a) is read from the constants, not run. A-10 is the check.
*   The donors' line numbers cited as provenance were not re-read for drafts 2 and 3, except `guard.rs` and
    `search.js`. Tauri's `eval_with_callback` bound (`Fn + Send + 'static`) is taken from the second review, not
    re-read.
