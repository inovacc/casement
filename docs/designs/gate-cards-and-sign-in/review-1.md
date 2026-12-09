# Review 1 of "P5c: the gate, cards, the lock credential and sign-in fill"

Status: resolved

*   **Target:** `../gate-cards-and-sign-in.md`, draft 1 (rev:001, 2026-11-22T06:39:15Z), full file
*   **Readers:** two Goldfish readings by fresh, read-only agents that had none of the author's history: design
    (`egm:egm-design`) and implementation readiness (`egm:egm-implementation-readiness`)
*   **Verdict of both:** not ready to build
*   **Resolved in:** draft 2 (rev:002, 2026-11-22T06:51:19Z)
*   **Method:** `egm-resolve`. The interactive gate was replaced by the operator's standing direction for this
    slice, carried by the session as nine fixed directions; every finding was taken as PROPOSE FIX. None was
    contested, escalated or declined
*   **How the findings are worded here:** the readings were returned in the session and were not saved as files.
    Each finding below is the author's restatement of it, with the line of draft 1 it was raised on. The readings'
    own severity words were not kept and are not invented here

Every statement draft 2 makes about the code or the pinned library was read at the cited line while draft 2 was
written. What was not read is under "Not verified" in the document.

## Design reading

| # | Finding (draft 1) | Done in draft 2 |
|---|---|---|
| 1 | The cleared id bound a domain and an operation, not the write's parameters: a runtime could delete another row under the id (R-18, `:252-256`) | `Broker::clear(domain, operation, id, params)` records the canonical parameters; `ask` refuses a write whose parameters differ (`conflict`). R-18, check 6; A-5 |
| 2 | The card's lines, the digest, the snapshot and the outcome were all the runtime's answers: the person confirmed the runtime's word (R-11, R-17, R-20) | The shell is the witness for the first tool: it reads the row through `Broker::shell_read` and the store crate, builds the lines, the digest and the snapshot (the whole row, with `source`, `source_id`, `profile`), and observes by its own read and the broker's audit row. R-11, R-11b, R-16, R-17, R-20. What the runtime still does is said in the Overview and R-11, R-19; the general shape for a tool whose state the shell cannot read is a Non-Goal |
| 3 | The argument `row` could not be obtained: `SavedPosting` has no id a person sees (CUJ 1, `:390`) | `SavedPosting` gains `row`; `/postings` and `/tools call saved_postings_list` print it; keying on `link` rejected from the code (absent, not unique). R-39 |
| 4 | The threat row "a runtime that is wrong or taken over" claimed more than the design gives (`:99`) | The defence is stated for a wrong runtime or one confined to its pipe. A taken-over worker of the same Windows user can open the stores and the gate file directly: named as not defended until workers run restricted, with a backlog row owed; the lock and the delay are not claimed to resist it. Threat model, R-8a |
| 5 | The first observation deleted a real row of the operator's (D-4, `:517`) | Proven first on a seeded scratch folder (tests; the running application cannot be pointed at one without touching the identity rules, said with the lines); one automatic whole-file copy by `VACUUM INTO` before the first real execute, at a named path, kept; the real deletion is the operator's own act on a posting he chooses, after his word. R-17a, Acceptance, D-4 |
| 6 | The id was released after the observation, so a write arriving after a deadline could land (R-20, `:261-264`) | `withdraw(id)` and `release(id)` run before the shell looks; a late ask is `unrecorded`; `applied` needs the id consumed and an audit row with `rows == 1`. R-20; A-6, A-7 |
| 7 | One prompt, indistinguishable, for five acts; `card_decide` callable from `main` too; a card's lines could be drawn as markup (R-12, R-13) | The prompt's message is written by the shell per act from its own table and the row's ids, never outside text (R-8c); `card_decide` and `card_decline` accept the label `lumi` only (R-12; A-15); lines are text through the two existing passes (R-12a) |
| 8 | The gate was held across the operating system's dialog (R-8b, `:181-182`) | The prompt is raised before the gate's mutex is taken, on a blocking thread, with a 120 s limit; its result is handed in as a one-shot. R-3a, R-8b |
| 9 | R-8a could not be built on `verify -> bool`: every result but acceptance became a counted `gate.wrong` | The seven results are mapped before the gate is called; only `Verified` and `RetriesExhausted` reach it. A dismissal is not counted. R-8a, R-8b; A-11 |
| 10 | A transient "unavailable" was a one-way move to `RECOVERY_REQUIRED`, which also stops turns | `status()` is `Missing` only when not enrolled, or enrolled with `NotConfiguredForUser` or `DisabledByPolicy`; busy and absent are `Present`. Nothing of the gate reaches the engine in P5c-1. R-8b, R-11a; question S-10 |
| 11 | What the lock locks was not stated (R-9, R-10) | Named "Changes locked" everywhere; R-10 lists the two things it stops and says it hides and closes nothing; CUJ 3 |
| 12 | Scope: the write filter in a turn, removal and recovery inside the first cut, and the fill's default-allow rule (R-30.4, `:311-313`) | The engine keeps write tools out of the model's catalogue until P5c-2 (R-11a); removal and the recovery surface are out of P5c-1, with the one unavoidable part said (R-8.2, R-8.3); a load is filled only when the shell marked it at the person's own act, and a load with no mark is not filled (R-30.4) |

## Implementation-readiness reading

| # | Finding (draft 1) | Done in draft 2 |
|---|---|---|
| 1 | The draft relied on the library's `Desk` and listed its fit as not verified (`:494`, `:563-567`) | P5c-1 is host code for steps 9 to 12 over the `action` table, with the library's `Gate` and `card` functions named with their signatures and lines; `Desk` moves to P5c-2. R-3 |
| 2 | `row` (as design finding 3), with the contract's `deny_unknown_fields` and the store that selects the row and drops it | R-39, with the lines of the contract, the store and the import that change |
| 3 | The adapter did not fit the library: a prompt that was not shown, `status()` with no marker against `open_enrollment`, recovery asking two prompts, calls left unnamed (`begin_setup`, `stamp`) | Per-surface call sequences for enrollment, unlock, confirm and lock, in order, each naming `stamp`; `begin_setup` at start and `abandon_enrollment` for a process that died in enrollment; `status()` defined over two cells; the recovery sequence written with one prompt and deferred. R-5, R-8, R-8b, R-10, R-13 |
| 4 | No path through `route` for a proposal, and no way for a `gate.*` code to reach the person | `route` is unchanged; `call_by_hand` sends a write tool to `propose`, which has three answers; `gate.*` codes are the shell's own text and never pass `tool_code`. R-22b, R-22a |
| 5 | The contract's names and JSON shapes were not given | The table and shapes of "The contract of the first write tool"; `WriteDeclaration` and `WRITE_TOOLS` beside an untouched `TOOLS`; the tests that pin today's state and what happens to each. R-40, R-41 |
| 6 | The broker: `clear` and `release` collided with the existing `release(corr)`, and the order of checks was not given | `clear`, `withdraw`, `audit_of`, `copy_once` with signatures; `release` keeps its name and meaning; the order of the six checks, when the cleared write is consumed, and the code of each case. R-18 |
| 7 | The Windows prompt: dependency, features, trait and result mapping missing | The feature `Security_Credentials_UI` (a Cargo row), the trait `Prompt`, the seven-row mapping, availability checked first, plain and not parented for P5c-1, with what was read in the crate and what is from knowledge. R-8b, R-8d, Changes, Not verified |
| 8 | "Other gate reads wait for it" froze the window while a dialog was open | Readers use a copy; the prompt-raising commands are `async`; a second decide while one is open answers `host.prompt_open`. R-3a, R-13; A-12 |
| 9 | Step 14 was undefined for a delete: "prepare once more" on a deleted row answers `not_found` | The observing step for a delete is the shell's read (the row is gone) plus the audit row, in a four-row table. R-20 |
| 10 | The tables had no DDL, no retention, no id types; the history's own sentence forbids titles; `/history` edits not named | DDL for the four tables; id forms (`ac-<n>`, `sn-<n>`); retention (snapshots not pruned while no restore surface exists); cards and snapshots are the person's own records in a file of their own, so `history.rs:15` stays true; the episode and steps `card_decide` writes and the `/history` edit. R-22, R-22a |
| 11 | Scope contradictions and wrong file rows: `src/home.tsx` does not exist, `shell.rs` unnamed, the capabilities row a no-op | P5c-1 restated as an explicit rule list with what is left out and where it goes; Home is `src/home.ts`; the tray is out of the cut and `shell.rs` is not touched; the capabilities file is listed as not changed, with why. "The first cut", Changes |

## Citations corrected

| Draft 1 | Correct |
|---|---|
| `CredentialStore::verify` at `gate/src/lib.rs:352` | `:353` |
| the untrusted-content notice at `tools/src/card.rs:213` | `CardWords::notice` at `:217`; `:213` is the fallback sentence |
| R-9 implied a voided decision leaves its row `proposed` at step 12 | the library ends that row `refused` (`tools/src/decide.rs:535-538`); R-16 and R-17 say `refused`. A lock leaves cards that were not being decided `proposed` (R-9) |

## Changes draft 2 makes that no finding asked for

Each follows from a fix above and is listed so it is not read as silent:

*   The action rows, snapshots, security events and the gate record move from `history.sqlite` to a file of their
    own (new decision D-12). It is the consequence of readiness finding 10.
*   D-8 changes from "a dismissed prompt counts" to "it does not" (design finding 9 and the fixed direction).
*   Four host codes are introduced: `host.prompt_dismissed`, `host.prompt_unavailable`, `host.prompt_open`,
    `host.window_hidden`. The specification names none; question S-1 asks.
*   Two questions for the specs session are added: S-9 (a lost reply with an observed write) and S-10 (a transient
    unavailable prompt and recovery).
*   D-11 (retention of security events) is new and left open.

## Not resolved

*   Nothing of the two readings is left without a change. Draft 2 has not been read by a Goldfish reviewer or by the
    independent reviewer; the fixes above are the author's and unreviewed.
*   Three things draft 2 states and does not settle, each visible in the document: the last row of R-20's table
    (S-9); the P5c-1 state `RECOVERY_REQUIRED` with no way back inside the application until P5c-2 (R-8.3); the
    behaviour of the plain Windows prompt, which was read in the crate and not run ("Not verified").
*   A backlog row for restricted workers is owed (proposed B-49). This resolution edits only the two documents.

## Count

23 findings: 23 fixed, 0 contested, 0 escalated, 0 declined. 3 citations corrected.
