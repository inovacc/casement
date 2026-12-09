# SP-B, review 1: the Goldfish findings on draft 1 and what was done with each

Status: resolved

*   **Target:** `docs/designs/packs-and-page-scripts.md`, draft 1 (rev:001), full file
*   **Date:** 2026-11-22
*   **Reviewers:** three fresh, read-only `egm:egm-*` agents with none of the author's history: implementation
    readiness (R), design (D), codebase details (C). All three said not ready
*   **Resolved in:** draft 2 (rev:002)
*   **Method:** `egm-resolve`. Its interactive gate was not run: the operator was working elsewhere and the main
    session gave eleven fixed directions for the resolution. Every finding was valid (PROPOSE FIX) and was applied;
    none was contested, escalated or declined. Where two reviewers disagreed, the code-accuracy facts decided

Rule numbers below are draft 2's.

## Readiness (R)

| # | Severity | Finding | Done |
|---|---|---|---|
| R1 | Blocker | The guard, the manifest and the script are defined by pointing at donor files outside the repository | Fixed. R-5 holds the six match kinds and the whole rule table; R-4 holds the manifest's JSON types; the first cut holds the script's algorithm in prose. Donor lines are provenance only |
| R2 | Blocker | The composed text and the result's wire form are undefined | Fixed. R-8 writes the composed text literally; R-13 says what the callback hands back in each case; R-17 defines `bytes` and "malformed" |
| R3 | Blocker | The pattern grammar and the choice of tab are undefined | Fixed. R-4a (parsed address, exact host, `*` last in the path, query and fragment ignored); R-10 step 6 (active tab, else most recently active) |
| R4 | Blocker (A-8) | No harness runs a script against an HTML fixture | Fixed. `vitest` with `jsdom`; the composed text is a checked-in file a Rust test pins; fixture and expected-rows paths named |
| R5 | Blocker (A-11) | No path or shape for what the step holds | Fixed. R-29: the shell keeps run facts by correlation id; the step's shape and the three functions to change are named |
| R6 | Major | "The count matches what the page shows" is not checkable | Fixed. A-12: at least one posting, and each returned row matches a card present in the page |
| R7 | Major | The load count double-counts and may not move on a single-page site | Fixed by removal. R-22 moves load counting, `/ledger` and its case out of the cut, and records the `Started` filter and the history-API limit for the slice that builds it |
| R8 | Major | The contract is incomplete: `place`, `total`, `dropped`, types, strings | Fixed. The IPC section defines each; the first cut gives the Rust types and the four strings |
| R9 | Major | State after a failed or late run is unspecified | Fixed. R-15 (busy until the late value, a navigation or a close), R-21 (the interval runs from the start, whatever the outcome), two fixed details in R-10 steps 7 and 8 |
| R10 | Major | The removed set is described, not listed | Fixed by removal. The shell strips no invisible character (R-18, R-27); the library's set is cited and its gap is Q-7. The shell's control pass lists its ranges |
| R11 | Major | The code-to-model mapping is not actionable | Fixed. A table of every code as `tool_code` maps it today, with "changed by P5b-1: no" on each row; the runtime returns the ask's refusal unchanged (R-24) |
| R12 | Nit | `/packs` and `/ledger` have no output format; line references drifted; the stub cannot serve | Fixed. R-23 gives `/packs` with an example; `/ledger` is out of the cut; citations corrected; the `Pages` trait's three new functions are written |

## Design (D)

| # | Severity | Finding | Done |
|---|---|---|---|
| D1 | Blocker | `match` is the only thing binding a script to a site and its semantics are undefined; a look-alike host could be read | Fixed. R-4a; A-3 (pattern shapes refused) and A-6 (look-alike host, user name, port) |
| D2 | Blocker | The cleaned value passes through the runtime before the model; the step's facts never reach the shell | Fixed. R-27: the fence and the control pass run in the shell on the runtime's answer. R-29: the facts are the shell's own |
| D3 | Major | The page's address is page-controlled and was exported unbounded | Fixed. R-11 and the IPC section: the address is never exported; R-16 compares inside the shell |
| D4 | Major | Which application and which tab is ambiguous | Fixed. R-10 steps 5 and 6: allowed applications are an intersection; live address; A-5 and A-6 carry the two-application and two-tab cases |
| D5 | Major | The deadline does not stop the script; retries can pile up | Fixed. R-15. "A second deadline in a turn" is scoped to the tab, because the pack host does not know turns (D-10) |
| D6 | Major | A failed script looks like a page with no postings | Fixed. G6; the wrapper's catch and marker (R-8, R-13); the required shape with `seen` (R-17); the two refusals of R-24; A-13's signed-out half |
| D7 | Major | The size bound comes after receipt and an honest page can pass it; the row cap lived only in the script | Fixed in part. Bounds are enforced in the script, the shell and the domain (R-27a) and sized to the library's cap. The buffering of a hostile value before any check is stated as an accepted cost in the threat model and stays in "Not verified" |
| D8 | Major | The cleaning set is narrower than "what a person would not see"; hidden elements and keys are not handled | Fixed. Controls become spaces (R-18); keys are constrained (R-17); the script skips elements that are not rendered. The rest of the invisible set is Q-7, not a host rule |
| D9 | Major | The guard's rule table is not in the document that owns it; timers and scrolling would pass | Fixed. R-5, with "Read" rows for timers, scrolling, navigation and field values; A-2 is table-driven |
| D10 | Major | The fixed opening and closing are not specified; modules would land on the page's globals | Fixed. R-8; A-9 runs the script twice and checks no new global |
| D11 | Major | Nothing says how page text is drawn in the shell's own webview | Fixed. R-31, a threat-model row, A-16. How the panel itself draws a command's text is in "Not verified" |
| D12 | Nit | The first cut carries parts with no consumer | Fixed. Load counting and `/ledger` are out; the hash is printed by `/packs` and written to the step; one module at most; the posting id is bounded to 15 digits |

## Codebase details (C)

| # | Severity | Finding | Done |
|---|---|---|---|
| C1 | Blocker | The "not verified" question has an answer: the library strips and fences every domain tool's result | Fixed. R-27 states it with the lines; the item left "Not verified" |
| C2 | Blocker | A strip in the shell zeroes the library's count and silences R-02.92 | Fixed. One cleaning: the library's. Alternative E records why draft 1's rule was dropped; Q-8 asks about a host's own count |
| C3 | Major | R-02.94 is not given on this path today | Recorded, not fixed here. A non-goal with its reason; Q-9. It is a distance of the host for every tool, for the as-built reading |
| C4 | Major | 64 KiB is twice the library's cap per tool | Fixed. R-27a: 20 rows, bounded fields, the arithmetic, and A-10 measuring with the library |
| C5 | Major | What `eval_with_callback` returns, and no rule for a script that throws | Fixed. R-13's table, from `wry` 0.57.3 |
| C6 | Major | The existing page seam cannot serve the rules | Fixed. The `Pages` trait's new functions and the `tabs.rs` changes are named |
| C7 | Major | Where `script` is authorized and what the spec left out | Fixed. The file table: `asked` arm, `lib.rs` wiring, `SCRIPT`, `ONE_DOOR`, `RULES` |
| C8 | Major | `Broker::caused` answers `unauthorized` for another domain's id | Fixed. R-10 step 3; A-5 |
| C9 | Major | The step cannot hold what R-29 lists | Fixed. R-29 |
| C10 | Major | `conflict` becomes `host.conflict`, and `retryable` is dropped | Fixed. The mapping table; the fixed details carry what `retryable` cannot |
| C11 | Major | Three unnamed touches: `tool_parameters`, the domain's `request`, the pinned tests; the front end | Fixed. All in the first cut, with lines |
| C12 | Major | The page-load hook fires twice per navigation | Fixed by removal, and recorded in R-22 for the slice that counts loads |
| C13 | Nit | `page_host.rs:66` is the wrong line; G2 was false as written | Fixed. Line 70; G2 excepts the two fixed texts by name |
| C14 | Nit | Other citations off | Fixed. `apps.rs:20-32`, `apps.rs:57-65`, `page_host.rs:113-136` |
| C15 | Nit | A-13 cannot tell the runtime's `busy` from the ledger's | Fixed. A-8 tests each source against the stub; A-15 accepts either fixed detail in the running app |

## Counts

39 findings (12, 12, 15): 35 fixed, 2 fixed by removing the feature from the cut (R7, C12), 1 fixed in part (D7),
1 recorded and left open with its question (C3). Contested 0, escalated 0, declined 0.

## Left open by the resolution

*   D7's residue: a hostile page can make the shell buffer a large value before the size check.
*   C3: the panel does not say what was removed from a result (R-02.94).
*   The choices the resolution made on its own are listed as D-9 and D-10 in the document.
