# Review 2 of "P5c: the gate, cards, the lock credential and sign-in fill"

Point-in-time record, 2026-11-22. Target: `docs/designs/gate-cards-and-sign-in.md` draft 2 (rev:002, commit
`f101520`), first cut only. Two inputs: one Goldfish reading (`egm:egm-design`, a fresh read-only agent with none of
the author's history, ten findings) and the answers of the specs session to S-1 to S-10 (LIB-62, recorded there in
`lumi/workbench/docs/BACKLOG.md`, branch `feat/harness-learning`). The resolution is draft 3 (rev:003). The
resolver is the document's author; draft 3 has had no reading.

The EGM resolve skill's interactive gate (the operator choosing per finding) was not run: the session's standing
rule is to act and report. Every finding was taken as PROPOSE FIX; none was contested, escalated or declined.

## The main answer, and what it changed

**LIB-62.** A system consent prompt as the gate credential is outside the specified text of `19`: section 2 names a
value "typed only on the host's own surface", and R-19.45 fixes the verifier as Argon2id over that value, one
credential per installation. The operating system's prompt appears only as the second factor of declaring the
credential lost and of recovery. It is the operator's decision, not a reading; the library gains no form for it
before he answers.

Done: D-1's proposed value is now the specification's (R-6): a PIN of 6 to 12 digits (R-19.117) typed in the shell's
own field, an Argon2id verifier with the parameters of R-19.45. The Windows prompt is the alternative, named a
deviation, and is not built. Everything of draft 2 that existed for the prompt is gone from P5c-1: the `Prompt`
trait, the one-shot adapter, the mapping of seven results, the 120 s wait, the availability cells, the
`Security_Credentials_UI` feature, the codes `host.prompt_*`, D-2 and D-8.

Settled from the text and the library, and what stays open:

*   **Where the verifier rests.** Not in the gate file: the marker and the failure count are "outside the credential
    store" (R-19.29, R-19.47). Proposed: one **new** Credential Manager entry, `InovaCC.Casement.Gate.Verifier`,
    because recovery is reachable "in the OS user's own credential store" and the administrator's path is "removing
    the verifier from the protected store". The text does not say with a MUST that the store is the operating
    system's (new question S-11). **A new Credential Manager target needs the operator's word**; before it a build
    works on a store in memory (R-6a).
*   **Where it is typed.** Home (`main`) for enrollment, unlock and recovery; the card (`lumi`) for a decision;
    never the message box; four commands, each with a label check, the value wiped after one gate call (R-7).
*   **Format.** Digits only, 6 to 12 (section 9). The second field at enrollment is the host's own guard (S-13).
*   **Attempts.** The library's count and delay, unchanged; the shell does not pre-empt them (R-8a).
*   **A forgotten PIN in P5c-1.** No "I forgot" control (the person's path needs the OS prompt: P5c-2). The cut
    carries the administrator's path R-19.52 requires documented: the person deletes the Credential Manager entry by
    hand, the next start is `RECOVERY_REQUIRED`, Home enrolls a new PIN through
    `start_recovery_by_administrator` and `complete_recovery` (R-8.3, CUJ 5). Rotation and removal are left to P5c-2
    and recorded as a distance from R-19.113.

## The ten findings

| # | Severity | Finding | Done |
|---|---|---|---|
| 1 | Blocker | A write admitted but not yet in its transaction could land after the shell recorded "nothing can still change" | R-18: for a write, the id's check, checks 4 to 6 and the consumption happen inside the `with` closure under the files' lock; `withdraw` and `release` take that lock first. R-20 row 3 is conditioned on `withdraw == true`, and a row 4 covers "admitted, refused by the store". A-6a parks a write between admission and transaction |
| 2 | Major | A crash between storing the verifier and saving the marker left a gate that could never enroll | R-4a.2: at start, a verifier with no marker is removed before `Gate::start`. A-16 |
| 3 | Major | One "not configured" reading at start put the gate in a recovery state the cut could not leave | Re-read for a typed PIN: the status given to `Gate::start` is `Present` or `Missing` only; a read that fails holds a refusal for that run and persists nothing (R-4a.3, D-13, S-12); `Missing` with a marker is the text's recovery, and the cut now has the way out of it (R-8.3). A-17, A-18 |
| 4 | Major | No final state for a failure after `applying`; the copy had no place in the order | R-17's table: copy → PIN, re-read, epoch → snapshot and `proposed`→`applying` in one transaction → the `card.execute` step → `clear` → execute, with what each failure leaves. A-19 |
| 5 | Major | A partial whole-file copy was trusted for ever | R-17a: `VACUUM INTO` a temporary name, `PRAGMA quick_check`, rename; a leftover temporary file is removed first. A-19 |
| 6 | Major | The "a prompt is open" flag had no stated life and only one surface checked it; a lock and unlock during a prompt let a voided decision through | Re-read: there is no dialog. What remains: one flag for the four value-taking commands, given back by a guard on return (R-7a, `host.decision_open`); the epoch is read under the mutex before `confirm_at` and compared at step 12 (R-13 checks 9 and 11); and the mutex is held from the state's check to `applying`, so no lock and unlock can fall in between. A-12, A-9 |
| 7 | Major | A lock during the prompt contradicted R-9, and `confirm_at` ran while `LOCKED` | R-13 check 8 repeats `authorize(ProtectedMutation)` under the mutex immediately before `stamp` and `confirm_at`; on failure the PIN is not verified and the row stays `proposed`. R-9 and A-9 say the same: a lock before the decision leaves `proposed`; after `applying` the one execute completes |
| 8 | Major | The prompt named a card id the card did not show | R-12: the card's title carries `ac-<n>`; the PIN field is on the card itself and its label names the act and the card |
| 9 | Minor | An unreadable gate record throttled the whole session with a false "30 s" | R-8a: the shell no longer refuses before the library; the surface says in words what happened, and the first presentation is answered `gate.throttled` and starts the real delay. A-19a |
| 10 | Minor | `card_decline` had no precondition | R-12b: a conditional update that names `proposed`, else `gate.action_not_pending`. A-8 |

The reviewer's "checked and found sound" list (the snapshot's nine columns, the digest compared inside the write, a
refusal leaving no audit row, the cleared write consumed once, two cards for one row) is unchanged in draft 3. Its
last item, a dismissed or unavailable prompt calling no counting function, no longer applies.

## The specs session's answers

| Id | Answer | Done |
|---|---|---|
| S-1 | No form for a system prompt today; none before the operator answers | not built; the alternative of D-1 |
| S-2 | No rule; undecided with the main question | undecided; applies to the alternative only |
| S-3 | No rule; same question | undecided; rotation of the typed PIN is R-19.48/49, in P5c-2 |
| S-4 | A lock that hides nothing is within the text (R-19.14, R-19.21, R-02.44); whether it is wanted is the operator's | R-10 says so; D-15 |
| S-5 | No rule; R-10.59 names signing in and sending; the conservative build is a card | R-35 and D-6 reversed: a fill is behind a card; R-30 gains condition 9; CUJ 4 |
| S-6 | One submitted value the host accepts (G3, R-19.18) | R-8.1; the second field is the host's guard (S-13) |
| S-7 | Yes by the words (R-19.71, R-19.77); no restore surface is required | R-17's wording |
| S-8 | `096430d` is an ancestor of `f10e6cc`; `spec/19` is unchanged; the gate crate gained `confirm_at`, the subject and the epoch (LIB-41); open finding on `Ledger::confirm` (`host/src/policy.rs:889`) | the header and R-3 corrected (draft 2 had the direction reversed). `git merge-base --is-ancestor 096430d f10e6cc` in `shared/specs` answers yes. A search of `src-tauri/src` finds no call of `Ledger::confirm`; R-3 says a later caller passes only the gate's own epoch |
| S-9 | `verified: true` is owed (R-19.75, R-19.76); the status for a lost answer is undecided; never retry | R-20 row 5: `failed`, `verified: true`, PROPOSED (D-14); R-19 says nothing is retried |
| S-10 | No rule for a transiently unavailable prompt; `RECOVERY_REQUIRED` refuses the start of any turn (R-19.147) | the first half no longer applies; R-5 and R-11a: a turn's start is refused in the two recovery states, the one thing of the gate that reaches a turn in P5c-1 |

## Changes no finding and no answer asked for

*   R-8.3 brings the administrator's recovery path into P5c-1, with `gate_recover`, CUJ 5 and A-18. Without it a
    forgotten PIN had no way back in the cut.
*   R-13 makes the whole-file copy a check before the PIN is verified, so a copy that fails leaves the card as it
    was; a decision with a wrong PIN therefore makes the copy.
*   R-22c lists this host's own codes. The `gate` table loses its `enrolled` column.
*   New decisions D-13, D-14, D-15; new questions S-11, S-12, S-13 (not sent).

## Unresolved

*   Whether the verifier must rest in the operating system's credential store (S-11), and the operator's word on the
    new entry (D-1).
*   D-13 departs from R-19.29 for a verifier that cannot be read; it is proposed, not decided.
*   The vault's store type was not read for a removal call or its size bound; Argon2id's cost on this machine was
    not measured; the function that starts a turn was not read.
*   The first write to `docs/designs/gate-cards-and-sign-in.md` in this round was followed by one `sed` that fixed
    three line citations and the revision time, against the rule of editor tools only.
