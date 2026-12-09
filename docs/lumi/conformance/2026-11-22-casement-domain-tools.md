# As-built reading: the domain tools of Casement (slice P4)

<!-- as-built reading · host: casement at d4dffc5 (branch feat/base-start) · read on 2026-11-22 · measured against the Lumi specification at 096430d (inovacc-shared/specs, folder lumi/, committed content only) -->

This reading records what Casement does today for a tool a domain declares (`saved_postings_list`, the one tool of
the `jobs` domain), read at the commit above and measured against the specification. It changes no rule. A
difference is a distance of this host. Nothing was run for this reading: no status here is `VERIFIED`. A status that
needs a real turn is `UNVERIFIED`. Only the operator declares a level met.

## What was read, and what was not

Specification, at 096430d:

- Read in full: `spec/02-conversation.md` sections 4 to 9 (lines 73-322); `spec/03-model-protocol.md`;
  `spec/22-presence.md` sections 5.8, 5.9, 5.10 and 6.5 (lines 326-424, 540-570) and its error row (line 589);
  `docs/conformance/README.md`; `docs/GOVERNANCE.md` section 2 lines 48-51 (the vocabulary).
- Read in part, by rule: `spec/10-host.md` sections 4.1 and 5.2 (lines 63-79, 391-402); `spec/19-authorization.md`
  section 5.1 (lines 664-678); `spec/08-records.md` R-08.10 (line 90) and the trace shape (line 313);
  `spec/16-semantics.md` section 5.4 (lines 335-355); `spec/23-autonomy.md` section 3 (lines 67-70).
- **Not read:** the rest of `spec/08`, `10`, `19`, `22`, `23`; sections 1 to 3 and 10 to 12 of `spec/02`; every file of
  `spec/conformance/`. No case `C-<R id>-<n>` was walked. Rules of those parts that bear on a host's tools are not in
  the table below; that absence is a limit of this reading and says nothing about the host.

Host, at d4dffc5, as evidence only: `src-tauri/src/registry.rs`, `src-tauri/src/tools.rs` (lines 1-259),
`src-tauri/src/engine.rs` (lines 81-129, 216-273), `src-tauri/src/history.rs` (lines 29, 345-400),
`src-tauri/src/supervisor/mod.rs` (lines 188, 854-862), `contracts/jobs/src/lib.rs` (lines 38-81), `src/tools.ts`.
The library under `shared/` was not read: what the library does with an entry (the order of dispatch, the trace, the
fence around outside text, the cap of a result) is `UNVERIFIED` here.

## Rule by rule

| Rule | What it asks, in short | Status | Evidence at d4dffc5 |
|---|---|---|---|
| R-02.69 | A tool's name: lowercase snake_case, a letter first, at most 64 characters, unique and stable | READ at d4dffc5 | `saved_postings_list`, `contracts/jobs/src/lib.rs:60`; uniqueness across domains is not checked by the host: a second entry of the same name is dropped without a line, `src-tauri/src/engine.rs:97-99` |
| R-02.15 (L8), L14 | A description names no undeclared tool and carries no client information | READ at d4dffc5 | `contracts/jobs/src/lib.rs:68` |
| R-02.14, R-02.18 | The set of tools a request declares; declarations in catalogue order | UNVERIFIED | The host declares every tool (`DeclareAll`, `src-tauri/src/engine.rs:243`), which the rule admits below C3; the class this host claims is not stated anywhere read, and the serialization is the library's |
| R-02.39 | An unknown name is answered `unknown_tool`, an undeclared one `tool_not_offered`, neither executed | UNVERIFIED | The turn's name check is the library's. In the host's own route an unknown name is refused before anything is asked, `src-tauri/src/tools.rs:75`; its code is D-2 |
| R-02.42 (L17) | A read tool runs in the turn's context only | PARTIAL | The request carries no context and the domain's store is one per Windows account, not kept per host context: `src-tauri/src/tools.rs:79-88`. The host has one context today; nothing would refuse another's identifier |
| R-02.43 (L25) | A private item is never in a result; one visibility filter in the data layer | PARTIAL | No item of the store carries a private mark and no filter exists. Postings hidden or absorbed in the donor were left out when the store was brought (`src-tauri/src/bring_postings.rs:21-23`), which is not a filter of the data layer |
| R-02.44 | A result follows the display rules of the host's screens; what a lock masks the result masks | NOT IMPLEMENTED | The route consults no gate state: `src-tauri/src/tools.rs:74-95` |
| R-02.46 | A result is fitted to the tool's cap (32 000 bytes) and says when it was cut | UNVERIFIED | The host passes the page whole to the library, `src-tauri/src/tools.rs:145-147`; the contract's page limit bounds it, the fitting is the library's |
| R-02.95, R-02.98 | A result that leaves something out says so in its envelope (`truncated`, `omitted`, `continuation_token`, `total_items`, `returned_items`, ...) and the person can see it | DEVIATES (D-1) | A page of 3 of 129 returns the contract's own members `postings`, `total`, `next` and none of the envelope's: `src-tauri/src/registry.rs:32-34, 48-50`, `src-tauri/src/tools.rs:145-147` |
| R-02.47 | A result's data kinds join the next upload row | READ at d4dffc5 | The kinds are handed with the result, `src-tauri/src/tools.rs:147`; the upload row is the library's |
| R-02.49, R-02.50 | A write tool never writes: it proposes a card | n/a | No domain declares a write tool; the route refuses one, `src-tauri/src/tools.rs:76-78`, and the catalogue leaves it out, `:134` |
| R-02.78 | Each read entry declares whether its results are untrusted; the model never sets it | READ at d4dffc5 | `.untrusted(true)`, `src-tauri/src/tools.rs:149`; set by the host for every domain tool, `src-tauri/src/registry.rs:8-9` |
| R-02.79, R-02.80 | The trace carries `untrusted`; the turn is labelled | UNVERIFIED | The library's; needs a real turn |
| R-02.90 to R-02.94 | Outside text is fenced, stripped of what no reader sees, and said to the model and the person | UNVERIFIED | The host's route does none of it itself (`src-tauri/src/tools.rs:144-148`); whether the library does it for an entry declared untrusted was not read |
| `spec/02` section 7, `spec/16` section 5.4 | A per-call code is `tool.<name>`; every code is `<family>.<name>` with a family of the closed list | DEVIATES (D-2) | A refusal reaches the turn as `runtime.<code>` (`runtime.busy`, `runtime.deadline`, `runtime.disconnected`, `runtime.not_found`, `runtime.invalid`, `runtime.unauthorized`, `runtime.unrecorded`): `src-tauri/src/tools.rs:97-104`. `runtime` is not a family of `spec/16-semantics.md:343-347` |
| R-08.10 | A tool trace holds the name, `ok`, the error code, the kinds, the bytes, `truncated` (and `untrusted`) and nothing else | UNVERIFIED | The library's; needs a real turn |
| R-10.29, `spec/10` section 5.2 | The catalogue entry's shape; the catalogue lists exactly the declarations the model can receive | READ at d4dffc5 | `name`, `kind`, `effect`, `pin_required`, `kinds`, `scope`, `labels` at `src-tauri/src/tools.rs:163-173`; a tool row and a catalogue entry are both made from the same registry row (`:131-151`, `:156-184`), yet an entry the library refuses is dropped while its tool row stays (`src-tauri/src/engine.rs:97-99`), so "exactly" holds only when no entry is refused |
| R-10.7 | Every scope carries a scope prompt the turn loads | PARTIAL | The domain's scope is registered with a prompt and the route `/`, the same route as the page scope: `src-tauri/src/tools.rs:161`. One of the two prompts is never the one loaded |
| R-10.8 | The build gate fails on a missing label, an unknown scope and the like | UNVERIFIED | Not read in the host |
| R-10.9 | A new capability is added as a tool, plus at most one host button | READ at d4dffc5 | The capability is the tool; `/tools` is a host command, no screen was added: `src/tools.ts` |
| `spec/19` section 5.1 | The operation entry: `name`, `mutates`, `outward`, `impact`, `title` per locale | READ at d4dffc5 | `src-tauri/src/tools.rs:174-181`, in `en` and `pt-BR` (`:106-108`) |
| R-22.53 | No read of the person's own data for Lumi outside a step; a tool answering from a kept copy says so with the copy's time | PARTIAL | In a turn the call is refused when no step is shown, `src-tauri/src/tools.rs:190`. The store is a copy brought once from the donor, and the reading says no copy time: `from_copy_at: None`, `src-tauri/src/tools.rs:122` |
| R-22.54 | A reading list under the step: what is searched, how many found, one line per item of identifying fields, an outcome of a fixed set, a closing line of counts | PARTIAL | Declared at `src-tauri/src/tools.rs:137-142` with `item_fields` `title`, `company` (`contracts/jobs/src/lib.rs:73`) and the one outcome `listed` (`:39`). The search sentence is the step's label and the search's fields are empty (`:141`, `:122`). That the list is drawn is `UNVERIFIED` (a real turn) |
| R-22.55 | The record of a list keeps its counts and nothing else; no line enters an event, a log or a listing | READ at d4dffc5 | `src-tauri/src/history.rs:397-400`; the call by hand ends its step with `found` and `read` only, `src-tauri/src/tools.rs:224-225` |
| R-22.57 | A detail line under the step names the kind of object | UNVERIFIED | The kind is recorded with the step (`src-tauri/src/tools.rs:214`, `src-tauri/src/history.rs:382`); the drawing was not read |
| R-22.58 | No silent mode; an operation whose step cannot be recorded is not started and fails `presence.step_unrecorded` | PARTIAL (D-3) | No setting turns a step off, and a call with no step asks nothing (`src-tauri/src/tools.rs:190`, `:215-221`). The code is not the rule's: the turn receives `runtime.unrecorded` (`:190`, `:103`) and the episode of a call by hand ends `step.unrecorded` (`:41`, `:218`), while the rule's code exists at `src-tauri/src/history.rs:29` |
| R-22.59 | The step is recorded, `running`, before the tool is dispatched | READ at d4dffc5 | The host's recorder writes the step and answers with its id or refuses, `src-tauri/src/history.rs:376-388`. That the engine asks it before dispatch is the library's: `UNVERIFIED` |
| R-22.60 | The id the recorder returned is handed to the tool's implementation with the call, and is in no argument, result or event | PARTIAL | The id reaches the implementation and is in no argument, result or event; it is not handed with the call: the recorder leaves it in a shared cell the tool reads (`src-tauri/src/history.rs:349-373, 386`, `src-tauri/src/tools.rs:190`), which names the right step only while one call runs at a time. P4's report said the specification gives no way; it does, in this rule |
| R-22.56, R-22.61 | A host operation for Lumi outside a tool call is a step; a step recorded before the surface exists | n/a | The runtime's start happens inside the tool call, under its step: `src-tauri/src/tools.rs:85-88` |
| R-23.7 | An operation's class comes from the host's registry, never from the model or the event | READ at d4dffc5 | `write` comes from the domain's contract into the shell's registry (`src-tauri/src/registry.rs:26, 77`) and the shell refuses a write (`src-tauri/src/tools.rs:76-78`). The autonomy extension is not declared, so no run reaches this tool |

Counts: VERIFIED 0 · READ 10 · DEVIATES 2 · PARTIAL 7 · NOT IMPLEMENTED 1 · UNVERIFIED 8 · n/a 2.

## The distances, and the smallest change in the host that would close each

- **D-1 (R-02.95):** a page says it is a page in the contract's words, not the envelope's. Close: where the shell
  builds the tool's output (`src-tauri/src/tools.rs:145-147`), add `total_items`, `returned_items` and, when a next
  page exists, `truncated: true`, `omitted` as a count and `continuation_token`.
- **D-2 (`spec/02` section 7, `spec/16` section 5.4):** `runtime.*` is no family. Close: in `tool_error`
  (`src-tauri/src/tools.rs:102-104`) answer `tool.not_found`, `tool.invalid_arguments` for the call's own refusals,
  and a `host.*` code for a runtime that is busy, late or gone (the names are question 3).
- **D-3 (R-22.58):** two spellings where the rule has one. Close: use `history::STEP_UNRECORDED` at
  `src-tauri/src/tools.rs:41` and for the refusal of `:190`.
- **R-02.42, PARTIAL:** pass the open context with the request and have the store refuse another's.
- **R-02.43, PARTIAL:** one visibility filter in the store's read once an item can be private.
- **R-10.7, PARTIAL:** give the domain's scope a route of its own, or fold its sentence into the page scope.
- **R-22.53, PARTIAL:** set `from_copy_at` to the time of the bring's marker.
- **R-22.54, PARTIAL:** a sentence of the listing in each locale ("Listing the saved postings, newest first, {limit}
  at a time"), with the call's fields.
- **R-22.60, PARTIAL:** take the id from the call itself if the library hands it; otherwise keep the cell and say so.
- **R-02.44, NOT IMPLEMENTED:** arrives with the host's gate; no lock exists in this host yet.

## Questions for the specification

These are not rules and decide nothing. Each is for the specification's own process.

1. **A tool whose handler runs in another process of the host.** The host routes the call from the shell to a child
   process of its own over a pipe and waits within a deadline (`src-tauri/src/tools.rs:74-95`). The specification
   says a read tool "runs in the host's data layer" (`spec/02-conversation.md:112`) and that the step's id is handed
   "inside the host" (`spec/22-presence.md:416-419`). A search of `spec/`, `docs/HISTORY.md`, `docs/REQUIREMENTS.md`
   and `blueprints/` for "another process", "out of process", "own process" and "LIB-59" at 096430d returned nothing.
   Whether a child process of the host is "inside the host" for these rules is not said.
2. **How a handler learns the step it runs under.** The specification states it: R-22.60
   (`spec/22-presence.md:416-419`). The host could not take the id from the call and reads it from a cell its own
   recorder fills. The question is for the reference library, not for a rule: does the tool's implementation receive
   the id with the call.
3. **Codes of a tool whose runtime is busy, late or gone.** The host answers `runtime.busy`, `runtime.deadline`,
   `runtime.disconnected`. The closed list of families has no `runtime` (`spec/16-semantics.md:343-347`) and the
   per-call codes of `spec/02-conversation.md:274` name none of the three cases. Which family and which names.
4. **A tool called by a person's command, with no model.** `/tools call` runs the same route under an episode and a
   step the host writes (`src-tauri/src/tools.rs:207-236`). The proposed answer to Q-22.8 says a person's command that
   reads Lumi's own records is the person's act and has no step (`spec/22-presence.md:440-447`); it does not speak of
   a command that calls one of Lumi's tools on the person's own data. Step or no step.
5. **The search sentence of a tool that runs no search.** `search_sentence` is required when `reads_personal_data` is
   true (`spec/22-presence.md:558-559`) and the list opens with "the search the tool ran"
   (`spec/22-presence.md:340-341`). A tool that lists a page of a store runs no search; the host reused the step's
   label. What the sentence is for a listing.
