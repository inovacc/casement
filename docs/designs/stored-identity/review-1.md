# Goldfish Annotated Review Report: SP-D1, round 1

Status: resolved

**Target:** `docs/designs/stored-identity.md` (full file, draft 1 at rev:001; the edits made draft 2, rev:002)

Date: 2026-11-22. Three Goldfish readers on Fable, read-only, with none of the author's history:
`egm-implementation-readiness` (12 findings), `egm-design` (12), `egm-codebase-details` (15). The operator was away,
so the resolution gate of `egm-resolve` was not put to him: the main session gave the direction and the author applied
it. Every choice made that way is a PROPOSED default in the document's "Open decisions". No finding was contested:
the ones the code reader raised were against the code, and the others described gaps a fresh reader really met.

Words used: **applied** (the proposed change, or its equivalent, is in draft 2); **applied differently** (the gap is
closed another way, said here); **not applied**.

## Readiness reader

| # | Severity | Finding, in short | Done | Where in draft 2 |
|---|---|---|---|---|
| 1 | Blocker | The seeding's start states are incomplete and contradict each other | applied | the table of R-13, nine rows; a missing development folder seeds an empty permanent one |
| 2 | Blocker | R-12's timing cannot be met; two starts can seed at once; R-5 forbids the literal the source needs | applied | R-13 (first statement of `setup`, after the single-instance mutex); R-7's stated exception; process id in the sibling name |
| 3 | Blocker | "Development build" is never defined | applied | R-3, one function read by everything |
| 4 | Blocker | The Hello key name treated as copyable; A-6 has no failure branch | applied differently | the `Dev` targets are gone (R-9), so nothing is copied between targets; the Hello name is stated as not an entry |
| 5 | Blocker | A-1 needs a release build; P3b's finish line is undefined | applied | the split into P3b-1 and P3b-2; S-1 records the command; R-8 says `TAURI_CONFIG` is not used |
| 6 | Major | No user-visible text or channel | applied | "Messages", M-1 to M-8 with channel and exit code |
| 7 | Major | The copy's formats and edge cases are open | applied | R-14 steps 2 to 4, R-15 (schema, time format), R-18 (no window during the copy), `<permanent>` in the sibling name |
| 8 | Major | Nothing prevents seeding from a running development build | applied | R-14 step 1, M-5, case S-6 |
| 9 | Major | No file-change list or function boundaries | applied | "Changes", per part |
| 10 | Major | The acceptance instruments are undefined or optional | applied | one instrument per case; `/measure` prints identifier, kind and folders (B-7) |
| 11 | Nit | G2 and R-17 false as worded | applied | G2 scoped to the seeding; R-17 likewise |
| 12 | Nit | The status makes every rule provisional | applied differently | the status says P3b-1 may be built on the defaults because it changes no folder and no entry; P3b-2 waits for the operator (D-8) |

## Design reader

| # | Severity | Finding, in short | Done | Where in draft 2 |
|---|---|---|---|---|
| 1 | Major | A running development build does not reliably fail the seeding | applied | R-14 step 1 (the mutex), S-6 |
| 2 | Major | The seeding copies the vault file but not the envelope that opens it | applied | R-9 (one envelope for both builds), R-14 step 6 (the copied vault is opened before the rename), S-7 |
| 3 | Major | R-12's ordering is racy and its reason wrong | applied | R-13; the Tauri table says the plugin creates no file; S-10 |
| 4 | Major | What selects the target set is not specified | applied differently | there is one target set (R-9); what still depends on the kind reads R-3 |
| 5 | Major | The start-with-Windows entry is shared | applied | R-6, M-3, B-4, S-12 |
| 6 | Major | Builds older than P3b keep the development identifier with the permanent targets | applied differently | with shared targets an older build and a newer one read the same envelope, so they no longer disagree. What is left (an older build lacks the guard of R-10) is a backlog row |
| 7 | Major | An interrupted seeding has no rule | applied | R-13 rows 5 to 9, R-16, S-9 |
| 8 | Major | Size-and-count verification; first exercised on the real data | applied | R-14 steps 4 and 5 (hash, integrity check); S-11, a dry run without the rename |
| 9 | Major | "He can go back" is not true for data | applied | R-19 says what is lost; D-3's undo is gone; M-1 shows in every Development build; the real data in development is D-3 and D-7 |
| 10 | Nit | The guard tests the profile, not provenance | applied | R-8 (one command, no `TAURI_CONFIG`); `/measure` shows the identifier and the kind |
| 11 | Nit | The sibling name is a literal | applied | R-13, `<permanent>.seeding-<time>-<process id>` |
| 12 | Nit | The recovery-words folder is written by both builds | applied | R-21, a stated exception, with the header that tells the files apart |

## Codebase reader

| # | Severity | Finding, in short | Done | Where in draft 2 |
|---|---|---|---|---|
| 1 | Blocker | The cited transfer cannot copy a master envelope | applied differently | the rule that needed it is dropped; the fact is one of R-9's reasons |
| 2 | Blocker | `transfers.json` is stored, missing from the layout, and holds the folder and the target | applied | the layout table; R-14 step 7 rewrites `dest_path` in the sibling; S-8 |
| 3 | Blocker | More than one label, all built from `APP` | applied | the label table; R-11 names `APP` |
| 4 | Major | The envelope's binding to the target is answerable from the code | applied | the paragraph after R-11 (wrap 0 not bound, wrap 1 bound, this vault is wrap 0) |
| 5 | Major | Two targets, not three | applied | "Credential Manager targets and labels", first paragraph |
| 6 | Major | The autostart entry is shared; the code's test is the compile profile | applied | the Tauri table; R-6 |
| 7 | Major | The recovery-words location is shared and written | applied | R-21 |
| 8 | Major | The layout table omits stored things | applied | six rows added, and `seeded.json` |
| 9 | Major | `appDirectoriesOverride` left out | applied | the Tauri table; the first rejected alternative, with the reason corrected |
| 10 | Major | The single-instance plugin creates no file; seeding before it has no lock | applied | the Tauri table; R-13 |
| 11 | Nit | `casement.toml` resolves through `app_config_dir()` | applied | the layout row |
| 12 | Nit | `tauri-build` 701-712 is not a validation | applied | the row now cites 850-857 and claims only what is there |
| 13 | Nit | The worker holds a log file | applied | R-20 |
| 14 | Nit | The two citations for the earlier job-search application's kinds disagree | applied | "ST-45" cites the inventory line and the import module |
| 15 | Nit | `data/jobs.sqlite` is not at `stores.rs:18,49` | applied | "The Problem" and the layout row cite 18, 35 and 49 |

## Count

39 findings: 34 applied, 5 applied differently (readiness 4 and 12, design 4 and 6, codebase 1), 0 not applied,
0 contested, 0 escalated. The codebase reader's citations were taken as it gave them; the author re-read
`vault/mod.rs:125-140`, `vault/vault.rs:296-306` and `shell.rs:322-334` and no other line.

Not done in this round: a second Goldfish read of draft 2.
