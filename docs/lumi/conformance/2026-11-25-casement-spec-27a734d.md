# Casement, Lumi: distance to the specification at 27a734d

<!-- As-built record. Read 2026-11-25 by the specs session (Claude, same model as the author of the specification; Codex
did not read it) at casement commit 03f3565 (branch main), measured against the specification commit 27a734d
(inovacc-shared/specs, branch feat/harness-learning: all of main plus 275 commits). The four earlier applications that become part
of this host were read at their own commits. Not edited in place
after this date; a later reading is a new file. A reading is never a verdict. -->

## Notice

This host deviates from the present specification and has to be aligned with it. The operator asked for this notice on
2026-11-25, and said the same day that four earlier applications (job search, Instagram, browser and messaging) become part of Casement. Their
distances are therefore listed here as what arrives with their code; they are not notified one by one. The
specification rules; the host adapts (`lumi/docs/guides/migration-manual.md` in the specification tree).

## Scope

Source read only: nothing was built or run, and no case of `spec/conformance/` was walked. At most twelve distances
per product were looked for; there are more. Vocabulary: READ at, DEVIATES, PARTIAL, NOT IMPLEMENTED, UNVERIFIED.

## How this host gets Lumi

- Pin at `f10e6cc`, 17 commits behind `27a734d`; no binding text moved between the two.
- Only the entry crate `lumi` and the web package `lumi` of the core. The host is a copy of the example
  `browser-host`.

Invariants L1 to L31 by reading: 6 held, 3 deviating, 5 partial, 4 unverified. The structure is near; the seams are
stand-ins.

## Distances of Casement itself

| # | Rule | Cell | Evidence | What the specification asks |
| --- | --- | --- | --- | --- |
| 1 | L26 | DEVIATES | `src-tauri/src/sessions_host.rs:729`, `:898`: the send of `/sessions follow` has no card | A send to a session waits for the card |
| 2 | routing | DEVIATES | `src-tauri/src/lib.rs:268-273`, `:443`: `lumi_send` routes every message to the team orchestrator | The turn of `spec/02` and `spec/03` |
| 3 | seam | PARTIAL | `src-tauri/src/engine.rs:128-135`: `PassSeam` | A real seam that writes the row before the request |
| 4 | steps | PARTIAL | `src-tauri/src/engine.rs:160-170`: the step recorder is empty | Steps are recorded |
| 5 | store | PARTIAL | `src-tauri/src/engine.rs:188`: `MemoryStore` | Records persist |
| 6 | model | PARTIAL | `src-tauri/src/local_model.rs:24-31`: a stand-in | A real transport |
| 7 | router | PARTIAL | `src-tauri/src/team.rs:131-146`: routing by keyword | See `spec/17` |

## What arrives with the four earlier applications

Each row is a distance of that application's code at the time of the reading. Code that arrives must not bring it in; where the core already
has the module, the application's copy is dropped and the core's is imported (H-185, H-186).

| Application | Evidence | Cell |
| --- | --- | --- |
| Earlier job-search application | `mail_signals`, declared a read, writes; `calendar_propose` built as `Entry::read` | L2 DEVIATES |
| Earlier job-search application | the mail stage is confirmed by one press | L26 DEVIATES |
| Earlier job-search application | `NoSnapshot`; gate state not persisted | L3 DEVIATES |
| Earlier job-search application | the 24 recovery words are shown | R-10.65 DEVIATES |
| Earlier job-search application | own `detect.rs`, `intercept.rs`, `secrets.rs`, `SecretForm.tsx`, `setup.rs`, `guard.rs`, `crates/vault`, all present in the core at its own pin | duplicate of the core |
| Earlier Instagram application | `/library release` writes to an outside site with gate `none` | L2, L26 DEVIATES |
| Earlier Instagram application | a timer starts that write | L27 DEVIATES |
| Earlier Instagram application | 24 words shown; rail of 28 px | DEVIATES |
| Earlier browser application | `calendar_create` writes at once as `Entry::read`; `GateState::Active` with gate `none` | L2 DEVIATES |
| Earlier browser application | credentials are filled when a page loads | DEVIATES |
| Earlier browser application | a debug capture keeps bodies | L6 DEVIATES |
| Earlier messaging shell | `set_setting` and click or type on a page run inside the turn | L2 DEVIATES |
| Earlier messaging shell | `"snapshot": null`; rows written after the send | L3, L15 DEVIATES |
| Earlier messaging shell | its Lumi audit switch writes bodies | L6 DEVIATES |
| Earlier messaging shell | the hash is not of the posted bytes on the unified route | DEVIATES |
| Earlier messaging shell | the arrival of a mail starts a turn with those tools (inferred) | L27 DEVIATES |

The earlier job-search, Instagram and browser applications each declare level C0; by
this reading none of the three fits it.

## What follows in this host

1. Move the pin to the present specification commit.
2. Replace the stand-in seams (3 to 6) with real ones; a host that already wrote real seams reported them to the specs
   session, and they belong in the core.
3. Close 1 and 2.
4. Take each earlier application's features onto the core as they arrive, with the rows above closed at arrival and not after.
