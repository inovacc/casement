# SP-B, review 2: the findings on draft 2 and what was done with each

Point-in-time record, 2026-11-22. Two Goldfish (fresh, read-only, no history of the drafting session) read draft 2
(rev:002) of `../packs-and-page-scripts.md`: implementation readiness (10 findings) and design, security first (9
findings). Both said not ready to build. Draft 3 (rev:003) is the result. EGM's interactive gate was not run: the
main session's directions stood in for the operator's choices, and no finding was declined.

The design reviewer checked the byte arithmetic of R-27a against the library and found it correct (envelope 171
bytes; the 19 commas between rows were missing and are now counted). The readiness reviewer found every `file:line`
citation of draft 2 into the code accurate.

## Readiness

| # | Severity | Finding | Done in draft 3 |
|---|---|---|---|
| R1 | Blocker | R-4 refuses a pack whose folder holds an unnamed file, while fixtures, composed text and the test sit in that folder; and a loader over `include_str!` sees no folder | The pack folder holds only the pack (R-1); tests live in `packs-tests/<pack>/`; the folder rules are a test of `crates/packs` that reads `packs/` (R-2a) |
| R2 | Blocker | The pack host's state, and the path of the run facts, are left to the builder | R-29 (the life of an id, `Answered`, the changed `route`, `Call`, `call_by_hand`, the slot beside `running_step`, facts for failed runs, nothing outlives the id) and R-29a (the struct, `Arc` in managed state, `answer`'s signature, applications injected) |
| R3 | Major | Stalled against busy is undefined; a second `deadline` is unreachable | R-15 rewritten: a pending run is busy inside its deadline and stalled after it; step 7 of R-10; no counter; A-8 |
| R4 | Major | The harness is not installable as described | Versions (the library's own: vitest ^3.2.4, jsdom ^26.0.0), `pnpm add -D` and the lock file, `vitest.config.ts` with explicit include and jsdom, `tsconfig.json`, `pnpm test` in CI. Installing beside Vite 7 is "not verified" |
| R5 | Major | A-16 cannot check R-31 | A-16 reworded to the returned string with the `@tauri-apps/api/core` mock; A-16b is the running-app case; R-31 says so |
| R6 | Major | The `Pages` extension does not compile; `Finished` would free a tab | `Result<(), Read>` with `Read::Unreadable`; `Fn` over `Mutex<Option<Sender>>`, second callback ignored; an unreadable tab is left out; `Started` only (R-15, the `tabs.rs` row) |
| R7 | Major | The contract row omits `ToolDeclaration` members | Constant names, the description, `items`, `total`, `cursor`, and "na Busca de Vagas" |
| R8 | Major | The script algorithm is ambiguous | Subtree skipping, what counts as `hidden`, the cap's outcome, white space and control characters, the root and the `hidden` attribute: one sentence each (steps 1, 4, 5) |
| R9 | Minor | No `.gitattributes`; CRLF changes the composed text and the hash | `.gitattributes` with `eol=lf` and the loader normalises CRLF (R-2); A-1 tries CRLF |
| R10 | Minor | Two `sha2` in the lock; a `:443` port vanishes in the parser | `sha2` 0.10 named (R-1); the port is refused on the raw pattern text (R-4a); A-3 |

## Design

| # | Severity | Finding | Done in draft 3 |
|---|---|---|---|
| D1 | Blocker | A refusal's `detail` written by a runtime reaches the model unfenced | R-27b, for every domain tool, the two that exist included: the shell forwards only a detail it made, R-24's two fixed ones, or a fixed sentence per code; A-7b |
| D2 | Blocker | The correlation id is bound to a domain, not to a tool or script; facts undefined for zero or several runs | R-10 step 3 and R-29: `route` binds the id to the tool's one script; one admitted run per id; `script.not_run`; facts taken when the call ends; A-5, A-7b |
| D3 | Blocker | The stall path contradicts itself | As R3 |
| D4 | Major | The guard misses compound assignment, several writes, bare calls, escapes, aliasing | Assign matches every assignment operator and `++`/`--`; a Call kind; the added Methods, Assigns and Words; Text `\u` and `\x`; case-sensitive names; the guard is stated as a lint, not containment, and not enough for folder packs (R-5, the threat model, D-1's undo); the author's traps listed |
| D5 | Major | A navigation between admission and arrival does not drop the value | R-16: `Started` since admission, or any change of the full live address; A-6 |
| D6 | Major | `hidden` counts the whole document; "not rendered" under-defined; `aria-label` is undrawn text | Counted inside the cards of returned rows only; subtree rule; `aria-label` dropped; fixture extended (A-9) |
| D7 | Major | The control pass runs after the reading list is built | R-27 step 1 before both `reading(...)` and `ReadOutput::new`; step 2 strips the invisible set from the reading-list copy only; A-7 |
| D8 | Minor | `max_output_bytes` is measured on WebView2's escaped text | Stated in R-17 and "Not verified"; A-12 records `bytes` |
| D9 | Minor | The patterns may not cover the operator's live address | The live address is recorded before the build, one pattern per form (first cut, "Not verified") |

## Left open

*   Nothing was declined. Three things the document cannot settle and says so: that vitest 3 and jsdom 26 install
    beside Vite 7; that the library ends a step after the tool's closure returned (R-29's slot relies on it); the
    signature Tauri gives `eval_with_callback`, taken from the reviewer.
*   D4's aliasing has no fix inside a text scan. It is accepted while packs are compiled in, and it is the reason
    D-1's undo now needs a containment of its own.
