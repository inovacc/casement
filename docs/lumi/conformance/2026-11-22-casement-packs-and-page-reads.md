# As-built reading: domain tools, the page host and packs of Casement (slices P4 to P5b-1)

<!-- as-built reading · host: casement at 72c7d0e (branch feat/base-start) · read on 2026-11-22 · measured against the Lumi specification at 096430d (inovacc-shared/specs, folder lumi/, branch main, committed content only) · library evidence read in the host's pinned submodule at f10e6cc -->

This reading records what Casement does today for the three tools its `jobs` domain declares
(`saved_postings_list`, `job_search_page_read`, `job_search_listed_postings`), for the page host that answers a
runtime, and for a pack's script evaluated in a third-party page. It follows the earlier reading of the same day
(`2026-11-22-casement-domain-tools.md`, host at d4dffc5) and replaces its statuses where the host changed. It changes
no rule. A difference is a distance of this host, or of the library where that is said. Only the operator declares a
level met.

Two commits are named because two things were read. The rules are read at 096430d, the head of `main` of the
specification's own clone. The library is read at f10e6cc, the commit the host's submodule `shared/specs` pins,
because that is the code the host links; what the library does at another commit is not claimed.

The answers of the specification's session to this host's questions are cited as LIB-60 (five questions, after the
first reading) and LIB-61 (eleven questions, on packs and page reads). They were given as "what the text and the
library say", decided nothing, and LIB-61 was read by that session on its branch `feat/harness-learning` at 2ab5562,
which this reading did not read.

## What was read, and what was not

Specification, at 096430d:

- Read by rule: `spec/02-conversation.md` section 4.7 step 7 (lines 180-185), section 5.5 (line 241 on), section 7
  (lines 258-280), line 112 and line 173; `spec/22-presence.md` lines 330-347, 389, 409-419, 546-568, 589;
  `spec/10-host.md` line 71; `spec/16-semantics.md` lines 343-355; `spec/26-capabilities-proposed.md` section 25.4
  (lines 742-748) and its status line (line 3); `docs/REQUIREMENTS.md` lines 113-117 and 243;
  `docs/conformance/README.md`.
- **Not read:** every file of `spec/conformance/`; `spec/03`, `08`, `13`, `19`, `23`. No case `C-<R id>-<n>` was
  walked. A rule of those parts is in the table only where the earlier reading had it and the host's evidence moved.

Library, at f10e6cc, as evidence of what the host links: `core/rust/tools/src/outside.rs` (lines 22-41, 153-181),
`dispatch.rs` (lines 244-282, 440-471, 499-567), `limits.rs:12`, `error.rs:57`, `catalogue.rs:77-79`.

Host, at 72c7d0e, as evidence only: `src-tauri/src/tools.rs`, `registry.rs`, `history.rs` (lines 29, 345-435),
`pack_host.rs`, `page_host.rs`, `engine.rs` (lines 58, 90-117, 248), `contracts/jobs/src/lib.rs`,
`crates/packs/src/lib.rs` (lines 243-265, 436-471), `packs/linkedin-jobs/lib/cards.js` (lines 30-52), `src/history.ts`,
`src/tools.ts`, and `docs/BACKLOG.md` for what was observed.

## Rule by rule

| Rule | What it asks, in short | Status | Evidence at 72c7d0e |
|---|---|---|---|
| `spec/02` section 5.5 (line 241) | A tool's parameters in the neutral form: a flat map from each parameter's name to its type and whether it is required | READ at 72c7d0e | `contracts/jobs/src/lib.rs:194-198` (`limit`, `continuation_token`; the other two tools take none). Two tests refuse a schema keyword as a parameter's name and a type that is not flat: `contracts/jobs/src/lib.rs:355-357, 401-403`; a third renders every declaration through the library's binding: `src-tauri/src/tools.rs:780`. A JSON Schema object here failed every turn until 8a61e4d (observed, below) |
| R-02.69 | A tool's name: lowercase snake_case, unique and stable | READ at 72c7d0e | `contracts/jobs/src/lib.rs:102, 105, 114`; uniqueness inside the registry is tested, `src-tauri/src/registry.rs:187` |
| `spec/02` section 7 (line 274), `spec/16` section 5.4 (lines 343-355) | A per-call code is one of the closed list, spelled `tool.<name>`; every code has a family of the closed list | READ at 72c7d0e | A call's own refusal is `not_found` or `invalid_arguments`; a call with no step is `presence.step_unrecorded`; anything else is `host.<code>`: `src-tauri/src/tools.rs:215-222`, tested at `:640`. The library writes the family before a bare per-call code, `shared/specs/lumi/core/rust/tools/src/error.rs:57`. The names `host.busy`, `host.deadline`, `host.disconnected`, `host.conflict`, `host.internal`, `host.unauthorized` are this host's: no rule names them (LIB-60). The earlier reading's D-2 (`runtime.*`) is closed |
| R-02.78 (`spec/02` line 173) | Each read entry declares whether its results are untrusted | READ at 72c7d0e | `.untrusted(true)` for every domain tool, `src-tauri/src/tools.rs:349`; a contract cannot say otherwise, `src-tauri/src/registry.rs:18-46` holds no such member |
| R-02.79, R-02.80 | The trace carries `untrusted`; the turn is labelled | READ at 72c7d0e (library) | The library labels the turn for an untrusted result, `dispatch.rs:566-567`, `:468-470`. The label on a real turn's record was not looked at: UNVERIFIED for the record |
| R-02.90 (`spec/02` line 181) | Outside text reaches the model inside a fixed envelope | READ at 72c7d0e | The host hands the runtime's answer to the library as a read output of an untrusted entry, `src-tauri/src/tools.rs:305-318, 349`; the library fences it in the shell's process, after the runtime answered, `dispatch.rs:537-538`, `outside.rs:153-181`. A runtime never hands text to the model itself. Test: `src-tauri/src/tools.rs:1094` |
| R-02.91 (line 182) | Characters no reader sees are removed; where the tool knows how the source is drawn, text hidden from its reader too | PARTIAL | Characters: the library's set, `outside.rs:33-41` (zero-width, bidirectional controls, tag characters); the host removes none itself from the model's copy, `src-tauri/src/tools.rs:292-301` strips only the person's copy. Hidden text: the listing's script leaves out the subtree of an element the page does not render, `packs/linkedin-jobs/lib/cards.js:41-52` (matches the rule: LIB-61 Q-2). Not covered: the soft hyphen, U+2028/2029, variation selectors, fillers and private-use code points, which the rule's words reach and the library's set does not (the library's distance, LIB-61 Q-7); the other two tools read no drawn source |
| as-built, no rule (LIB-61 Q-10) | Control characters | recorded | The host replaces each C0 and C1 control character of a result by one space before either copy is made, `src-tauri/src/tools.rs:311`, `crates/packs/src/lib.rs:436`. A replacement is not a removal: nothing is counted, and no rule names it |
| R-02.92 (line 183) | When something was removed, the result says so inside the envelope, by kind and count | READ at 72c7d0e | Invisible characters: the library counts what its fence removed, `outside.rs:158-165`. Hidden elements: the script counts what it left out inside the cards of the rows it returns, the shell keeps the count with the run's facts and hands it to the library, `src-tauri/src/tools.rs:315-317`, `src-tauri/src/pack_host.rs:92`; test `src-tauri/src/tools.rs:1087`. The host removes nothing the library would not, so no removal goes uncounted (LIB-61 Q-8) |
| R-02.93 (line 184) | A tool MAY attach integrity flags its entry declares | n/a | No domain tool declares `integrity_flags` and none attaches a flag: `src-tauri/src/tools.rs:331-351`. Optional by the rule's word (LIB-61 Q-2) |
| R-02.94 (line 185) | When hidden text was removed, the panel says so beside that tool's step, in the host's fixed words | NOT IMPLEMENTED | Nothing in `src/` reads the trace's removed counts or draws a notice (a search of `src/*.ts`, `src/*.tsx` for `removed`, `hidden_text` and `R-02.94` returns nothing). `/history` prints `hidden <n>` in the step's script line, `src/history.ts:48`, which is a count in a listing the person asks for, not the notice beside the step. LIB-61 Q-9 |
| a failure's detail (no rule; library gap, LIB-61 Q-11) | A refusal's `detail` leaves the library as `{"error","detail"}`, outside the envelope, in a turn not labelled | recorded | The library: `dispatch.rs:257-282`. The host's guard: the detail of a refusal is the shell's own text for that call, one of the fixed details the tool's contract lists, or one fixed sentence per code; a runtime's or the supervisor's wording is never forwarded: `src-tauri/src/tools.rs:136-150`, tested at `:999`. The gap is the library's; the guard stays right after it closes |
| R-02.46 | A result is fitted to the tool's cap (32 000 bytes) | READ at 72c7d0e | The library fits after the fence, `limits.rs:12`, `dispatch.rs:549-553`. The listing is bound so its worst case fits: 20 rows, title 160 bytes, company and place 100, `contracts/jobs/src/lib.rs:43-45`; measured against the library in `src-tauri/src/tools.rs:1108` |
| R-02.95, R-02.98 (`docs/REQUIREMENTS.md:113, 116`) | A result that leaves something out says so in the envelope; the person can see it | PARTIAL | `total_items` and `returned_items` always; `truncated`, `omitted`, `continuation_token` while a next page exists: `src-tauri/src/tools.rs:234-248`, tested at `:674`. `summarized` and `artifact_ref` are never set (nothing is summarized or kept apart). The listing reads at most 20 of what the page shows and its envelope does not say more were on the page: `seen` stays in the step, `src-tauri/src/pack_host.rs:101-110`. R-02.98 for a turn: UNVERIFIED (the panel's drawing was not read) |
| R-02.96 | With the token Lumi asks for the next page | READ at 72c7d0e | The token is the request's own cursor as text, taken back at `src-tauri/src/tools.rs:176-183` |
| R-02.42 (line 112) | A read tool runs in the turn's context only | PARTIAL | Unchanged since the earlier reading: one context, nothing would refuse another's identifier |
| R-10.7 (`spec/10` line 71) | Every scope carries a scope prompt the turn loads | PARTIAL | The domain's scope is registered with a prompt and the route `/`, `src-tauri/src/tools.rs:361`; the page scope has the same route, `src-tauri/src/engine.rs:110`. Two scopes on one route: which prompt a turn loads was not observed, and one of the two is never the one loaded |
| R-22.53 (`spec/22` line 330) | No read of the person's own data outside a step; a kept copy says its time | READ at 72c7d0e | A call with no step asks nothing, `src-tauri/src/tools.rs:409-413`; the store's copy time is the bring's marker, `:387-399`, tested at `:837`; a page tool reads the source, `from_copy_at` `None`, `:1091`. A runtime's ask for a page or a script is answered only under a correlation id the broker admitted for a recorded step, `src-tauri/src/page_host.rs:127-137`, `src-tauri/src/pack_host.rs:289` |
| R-22.54 (line 335) | A reading list under the step: the search sentence, how many found, one line per item, an outcome, a closing count | PARTIAL | Declared per tool with one fixed sentence in `en` and `pt-BR`, placeholders filled from the call's own fields and counts: `src-tauri/src/tools.rs:260-283, 337-342`, `contracts/jobs/src/lib.rs:132-135, 149, 163` (enough by the rule's words: LIB-60, LIB-61 Q-6). The person's copy has no control and no invisible character, `src-tauri/src/tools.rs:311-313`. That the panel draws the list in a turn: UNVERIFIED (B-38 records it was not drawn in the turns observed) |
| R-22.55 (line 347) | The record of a list keeps counts and nothing else | READ at 72c7d0e | A step's counts are `found`, `read`, `outcomes`, `src-tauri/src/history.rs:431`, and for a script tool the member `script`: pack id, version, hash, script name, `seen`, `rows`, `dropped`, `hidden`, `bytes`, `src-tauri/src/pack_host.rs:101-118`. No title, company, address or host name. Two things to weigh, with no rule on either (LIB-61 Q-5): the pack's id names its site (`linkedin-jobs`); and when a read saw no posting link the member also holds `probe`, counts and path shapes of the page's links with digits and long segments replaced, `:114-117`, shown by `/history`, `src/history.ts:35-46` |
| R-22.58 (line 389) | No silent mode; an operation whose step cannot be recorded is not started and fails `presence.step_unrecorded` | READ at 72c7d0e | One spelling, `src-tauri/src/history.rs:29`, used at `src-tauri/src/tools.rs:219, 448`. The earlier reading's D-3 is closed |
| R-22.59 (line 409) | The step is recorded before the tool is dispatched | READ at 72c7d0e | Unchanged; the call by hand writes its step before it routes, `src-tauri/src/tools.rs:444-452` |
| R-22.60 (line 416) | The step's id is handed to the tool's implementation with the call | PARTIAL | Unchanged: the id is read from a cell the recorder fills, `src-tauri/src/tools.rs:402-413`, right only while calls are serial, which holds (`dispatch.rs:440-461`). The library does not hand the id: the library's distance (LIB-60) |
| a person's `/tools call` (no rule: LIB-60) | A step for a command a person types | recorded | The host writes an episode and a step for it, `src-tauri/src/tools.rs:435-480`: more than the text asks, harmless (LIB-60) |
| `spec/26` section 25.4 (line 742), PROPOSED | Authorization per site, account and category before reading sites "with no person asking" | n/a | PROPOSED, binds no host (`spec/26` line 3). By its words it does not reach the page a person has open in a turn (LIB-61 Q-3). The host asks no such authorization and starts no page load for a read |
| per-site pacing (no rule: LIB-61 Q-4) | A ledger of pace per site | recorded | The host's own: one minimum interval per script and profile, in memory, `src-tauri/src/site_ledger.rs` |
| a script evaluated in a third-party page (no rule beyond R-02.90 to R-02.94: LIB-61 Q-1) | | recorded | The text is shipped in the application and named by two ids; a runtime sends no text; the composed text checks its own document's origin and path first: `crates/packs/src/lib.rs:243-263`, `src-tauri/src/pack_host.rs:289-405` |
| `spec/13` | Design | n/a | Untouched by this work: no screen or component was added; the three commands answer as text in the panel |

Counts: VERIFIED 0 · READ 13 · DEVIATES 0 · PARTIAL 6 · NOT IMPLEMENTED 1 · UNVERIFIED 0 as a row's status (four
rows name a part that is UNVERIFIED) · n/a 3 · recorded as-built with no rule 5.

## Observed on the operator's machine on 2026-11-22

These are facts of runs, taken from `docs/BACKLOG.md` (rows 10 to 12 of the order, B-37, B-38, B-40, B-42, B-43).
They are not statuses and no level follows from them.

- Two real turns failed `platform.upstream_error` in 2 to 4 seconds while the domain tool's parameters were a JSON
  Schema object; with the neutral form (8a61e4d) a turn called `saved_postings_list` and answered (ep-12).
- A real turn called `job_search_page_read` and answered the open page's address (ep-15, 8 s).
- By hand, with no model: `/tools call saved_postings_list {"limit":2}` answered "found 129, read 2" with a
  continuation token; `/tools call job_search_page_read` answered the page's title and address, and `not_found` with
  no tab; four calls in a row after the reader-thread change, restarts 0.
- By hand: `/packs` printed `linkedin-jobs 0.2.1 listing 3c1d995d2433 loaded`; `/tools call
  job_search_listed_postings` answered "found 14, read 14", the five cards on screen right in title, company and
  place, every link rebuilt as `/jobs/view/<digits>/`; the step held `seen 14, rows 14, dropped 0, hidden 11, 2319 B`
  and no page content. Pack 0.1.0 saw no link on the live page and answered `not_found` with its fixed detail, never
  an empty list.
- Not observed: `job_search_listed_postings` in a real turn; the fence, the removal sentence and the label on a
  turn's record; a reading list drawn in the panel; a stalled tab; a navigation between the shell's check and the
  evaluation; a title holding markup drawn in the panel.

## The distances

Ordered as the migration manual orders them. Each says where it would close.

Invariants and security:

1. **R-02.94, NOT IMPLEMENTED (host; LIB-61 Q-9).** The host has a tool that removes hidden text and no notice beside
   its step. Close in the host: draw, beside the step, fixed words naming the tool's label and the kind, from the
   trace's counts.
2. **R-02.91, PARTIAL (library; LIB-61 Q-7).** The invisible set leaves classes out; to be decided class by class in
   the specification's tree. Nothing to close in the host: it must not remove what the library would not (Q-8).
3. **A host's own removed count (library; LIB-61 Q-8).** The library takes one count, of hidden paragraphs. A gap of
   the library.
4. **The failure detail of an untrusted entry (library; LIB-61 Q-11).** Unfenced and unlabelled in the library. The
   host's guard is in place.
5. **R-02.42, PARTIAL (host).** The open context is not passed with a request; one context exists today.

Shipped shapes:

6. **R-02.95, PARTIAL (host).** The listing's envelope does not say that the page showed more postings than the 20
   it may return. Close in the host: `truncated` and `omitted` when `seen` exceeds the rows returned.
7. **R-22.60, PARTIAL (library; LIB-60).** The step's id is not handed with the call; the host keeps calls serial.

Behaviour:

8. **R-22.54, PARTIAL (host).** The reading list is declared and built; it was not drawn in the turns observed (B-38).
9. **R-10.7, PARTIAL (host).** The domain's scope and the page scope share the route `/`.

Wording:

10. **Host codes with no rule (LIB-60).** `host.busy`, `host.deadline`, `host.disconnected` and the others stay this
    host's names until a rule names them.

Closed since the earlier reading: D-1 (the envelope's members), D-2 (`runtime.*`), D-3 (two spellings of the
unrecorded step), the copy time of R-22.53, the search sentence of R-22.54.

## What this reading could not determine

- Whether a turn's record carries `untrusted` and the removed counts for these tools: it needs a real turn and a read
  of the record; no paid turn was authorized for it.
- Which scope prompt a turn loads when two scopes share a route.
- What the specification's branch `feat/harness-learning` at 2ab5562 holds: LIB-61 is cited as that session sent it.
- The parts of the specification listed as not read above.
