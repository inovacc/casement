# P5c: the gate, cards, the lock credential and sign-in fill
<!-- rev:004 (RFC 3339) 2026-12-09T17:39:42Z -->

*   **Author:** the operator (owner of the decision); drafted by the Casement session
*   **Status:** Draft 3. It applies the second Goldfish reading (design, first cut only) and the specs session's
    answers LIB-62, recorded in [gate-cards-and-sign-in/review-2.md](gate-cards-and-sign-in/review-2.md); the first
    round is in [review-1.md](gate-cards-and-sign-in/review-1.md). Draft 3 itself has had no Goldfish reading and no
    independent review
*   **Date:** 2026-11-22
*   **Brief:** [gate-cards-and-sign-in/concepts_brief.md](gate-cards-and-sign-in/concepts_brief.md)
*   **Slice:** P5c (`docs/BACKLOG.md:28`), cut into P5c-1 to P5c-4 below
*   **Read against:** the Lumi specification and library as pinned in this repository at `f10e6cc`
    (`shared/specs/lumi`). `096430d` is an ancestor of the pin; `spec/19-authorization.md` is the same in both, and
    the pin's gate crate has `Gate::confirm_at` and the card's subject and epoch (LIB-41), which `096430d` has not
    (specs session, LIB-62 S-8)
*   **Needs the operator's word:** D-1 (the credential is a typed PIN, as the specification states, and its verifier
    rests in a **new** Windows Credential Manager entry) and D-4 (the first write deletes one real saved posting).
    "What a build may do before the operator's word" says exactly what may be built and run without it

--------------------------------------------------------------------------------

## Overview

Casement can read and cannot change anything. A tool that changes something is refused before it reaches a runtime
(`src-tauri/src/tools.rs:167-168`), and the engine is told on every turn that the gate is active
(`src-tauri/src/engine.rs:286`), which is true of nothing: there is no gate.

This document says how a change is proposed, shown, decided by the person and carried out once, in an application
made of a shell and one runtime per domain. It follows the sixteen steps of Lumi `19` section 4.3. For the first
tool the shell is the witness of every fact the person confirms: the shell reads the record itself, builds the card
from what it read, and observes the result by its own read. The runtime keeps the tool's declaration and forwards
the write; nothing it says is shown to the person as a fact. The credential is the one the specification states: a
PIN the person types in a field of the shell's own window, checked against an Argon2id verifier (R-19.45). The
document also says how the person locks changes, how a saved sign-in is stored through a form, and when a sign-in
form on a page is filled.

## The Problem

*   **No change is possible.** Every domain after `jobs` needs writes: keeping a post, a calendar event, a round's
    text. Each would otherwise invent its own confirm.
*   **The umbrella's lines predate the process split.** "The system's credential prompt, raised by the window on the
    server's request" (the earlier umbrella design, ST-33) names two processes that no longer exist in that form. Today the
    shell is the parent and holds the window (`docs/adr/0002-the-shell-is-the-parent.md`).
*   **A runtime chooses its store's operations.** The broker opens the file, but the runtime names the operation and
    its parameters (`crates/broker/src/lib.rs:175`). The broker's audit already records a write
    (`crates/broker/src/lib.rs:187`), and nothing ties a write to a decision.
*   **The three earlier applications disagree.** The job-search one confirms a calendar write with the Windows prompt.
    The Instagram one fixes the gate to active.
    The browser one removed cards and the prompt by the operator's decision.

## Goals

*   A write tool of a domain becomes a card. Nothing changes before the person decides, and the change runs once.
*   What the person confirms is what is written: the broker refuses a write whose operation or parameters differ from
    the ones the shell cleared for that card.
*   The gate has a real state, kept across restarts, shown as text.
*   The person can lock changes and unlock them.
*   A saved sign-in is typed in a form only the shell reads, and no step, log, event or model request ever holds it.
*   A sign-in form is filled only on the site's exact origin, on a load the person started, and never submitted.
*   The first cut is observable with no paid turn.

## Non-Goals

*   Grants, missions, sends, peers, agents and triggers (Lumi `19` sections 4.4 to 4.7, 4.11). A write tool whose
    registry entry would be a send is not declared in P5c.
*   **A write tool whose state the shell cannot read itself.** The first tool's record is one row of a store the
    shell opens through the broker. A tool whose current state only its runtime can produce (a page, a remote
    service, a derived value) needs a different witness; that general shape is a later cut and is not designed here.
*   **A restricted worker.** A runtime runs as the same Windows user as the shell, in a job object that is not a
    sandbox (`docs/adr/0006-supervision-by-job-object-and-heartbeat.md:23`). See the threat model.
*   **The Windows consent prompt as the gate credential.** It is outside the specified text of `19` (LIB-62) and is
    not built; it stays as the alternative of D-1.
*   Capturing a sign-in when the person submits a form (the earlier browser application; the earlier umbrella design).
*   Sealing the vault with Windows Hello, or changing how the vault's master rests.
*   A secret sent to a runtime. In P5c no IPC frame carries a secret, so the "secret message class" of ST-31 is not
    built: there is no such message.
*   Host jobs and the question of a write with no card per write (Q10 item 4 of the earlier umbrella design).
*   Restoring from a snapshot. The snapshot is taken and kept; a surface to restore one is a later slice.
*   macOS and Linux (deferred: Windows first).

## Definitions

Lumi's words, used here as Lumi defines them (`spec/19` sections 1 and 3; `spec/01-glossary.md:22`):

| Word | Meaning |
|---|---|
| Protected mutation | an operation that creates, changes or deletes data the host keeps (R-19.1) |
| Low-impact change | changes something, keeps no data, sends nothing; asked with a press (R-19.2) |
| Gate state | one of seven: `UNINITIALIZED`, `INITIALIZATION_PENDING`, `PIN_ENROLLMENT`, `ACTIVE`, `LOCKED`, `RECOVERY_REQUIRED`, `RECOVERY_IN_PROGRESS` (section 3.1) |
| Gate credential | the person's PIN: digits only, at least 6 and at most 12 (section 9, R-19.117), typed only on the host's own surface (section 2, `spec/19-authorization.md:94`) |
| Verifier | Argon2id over the PIN with a random salt, kept by the one trusted host component that checks the credential (R-19.42, R-19.45) |
| Enrollment marker | the time of the last enrollment, kept outside the credential store (R-19.29) |
| Action row | the record of one proposed change: `proposed`, `applying`, `applied`, `failed`, `cancelled`, `refused` (section 3.2) |
| Card | what the person is shown for one action row (section 6.1) |
| Authorization tuple | the action id, the operation, the resolved arguments, `before_digest`, the context, and the `manifest_version` (R-19.66, R-19.67) |
| Security event | the record of an enrollment, a verification, a lock, an unlock, a decision; it never holds the value nor a hash of it (R-19.53, R-19.54) |
| Secret form | the host surface where a value is typed for the vault (`spec/10` R-10.57) |

This host's own words:

| Word | Meaning |
|---|---|
| The PIN field | a field the shell's own front end draws for one act (enrollment, unlock, one card, recovery). It is never the Lumi message box (R-7) |
| The verifier store | where the verifier rests: one Windows Credential Manager entry of this Windows user (R-6a, PROPOSED) |
| Changes locked | the display name of the gate state `LOCKED`. It stops changes and nothing else (R-10) |
| Cleared write | the one write the broker admits for one action id: a domain, one stored operation, and the canonical JSON of its parameters, as the shell recorded them with `clear` (R-18) |
| Prepare request, execute request | the two requests a write tool has in a domain's contract |
| The gate file | `<app local data>\gate\gate.sqlite`: the gate record, the action rows, the snapshots and the security events (R-22). It never holds the verifier |
| Person-started load | a page load the shell marked, at the moment of the person's own act in the window, as started by that act. A load with no such mark is not person-started (R-30) |
| Fill | setting the values of a saved sign-in into a page's sign-in fields, with no submit |

## Threat model

What is defended, and against whom:

| Threat | Defence | Rule |
|---|---|---|
| The model confirms its own proposal | a decision is made only by a Tauri command that accepts a call from the `lumi` webview alone, with the PIN the person typed on the card; no tool reaches it. In P5c-1 the model is offered no write tool at all | R-12, R-13, R-11a |
| A runtime that is wrong, or one that an attacker steers but that is confined to its pipe, writes with no decision | the broker admits a write operation only as a cleared write: the id, the domain, the operation and the parameters must be the ones the shell recorded, once | R-18, R-19 |
| That runtime changes the change after the person saw it | the card, the digest and the snapshot are built from the shell's own read; the cleared parameters carry the digest; the store operation compares it inside the transaction that writes | R-11, R-16, R-18a |
| That runtime reports an outcome that did not happen, or writes after a deadline | the cleared write is consumed and withdrawn under the lock the write itself runs under, so after the shell takes the id back nothing can still land; the outcome is the shell's own read plus the broker's audit row | R-18, R-20 |
| A person at the unlocked machine who does not know the PIN confirms a card | the verifier; 5 failures, then a delay (R-19.46, R-19.47) | R-8a |
| A page's text steers a proposal | P5c-2 (a turn); the card then says so and names the tools whose results came before it (R-19.64) | P5c-2 |
| A page, a tool result or the model asks for the PIN or a saved value | neither is ever a tool argument, a result, a step or an event; the PIN field exists only on a surface the shell draws for an act the person started; the secret form refuses to open in a turn the person did not start | R-7, R-24, R-26 |
| A page on another origin receives a saved sign-in | the shell compares the tab's address with the site's exact origin (SP-B R-4a), reserves the tab, and the fill text compares `window.location.origin` again before it touches anything | R-31, R-32 |
| A page lies about being the sign-in page | the fill needs the site's declared path and the site's own origin; a site that lies on its own origin receives its own sign-in, which it would receive when the person types it | R-30 |
| A frame inside the page receives the values | the top frame only | R-32 |
| A load nobody watched is filled | the window shown, the tab the active one, the load marked person-started, and the person's press on the fill's card | R-30, R-35 |

**Not defended in this cut, and said plainly** (the specification's own "not protected", `spec/19-authorization.md:806-808`):

*   **A worker process that was taken over and runs code of the attacker's choosing.** It is a process of the same
    Windows user. It can open `jobs.sqlite` and the gate file directly, without the pipe and without the broker,
    and it can rewrite the gate's row (state, failure count). The broker's rules, the lock and the failed-attempt
    delay do not resist it and are not claimed to. This stays so until workers run restricted (a restricted token or
    an AppContainer, which `docs/adr/0006-supervision-by-job-object-and-heartbeat.md:23-24` names and does not take).
    Backlog row B-49 holds it.
*   **Any other process of the same Windows user.** It can read the vault's master as Casement does
    (`vault.rs:70-76`, "readable by this Windows user"), read the verifier in the Credential Manager and try PINs
    against it away from the application (6 to 12 digits against Argon2id, with no delay), remove the verifier
    (which is the administrator's path, R-8.3), delete the gate file, and watch or draw over the window.

What a card shows: its id (`ac-<n>`) and the operation's verb in its title, who proposed it, the target, every change
line, whether it asks a press or the PIN, and the gate state as text (R-19.111, R-19.114). Every line's text is what
the shell read from the store, drawn as text and never as markup (R-12a). It never shows a saved value, and the PIN
field never shows its value back (R-19.110).

## Rules

A rule marked PROPOSED rests on an open decision of the table at the end.

### The gate

*   **R-1. Where it lives.** The gate, its record, the action rows, the snapshots and the security events are the
    shell's (`platform-architecture.md:254`), in the gate file (R-22). A runtime never learns the gate's state except
    through a refusal's code.
*   **R-2. One gate.** Casement has one gate for the whole application: one boundary in the sense of R-19.146.
*   **R-3. The library's gate is used; the decision steps are host code.** The shell holds one `lumi::gate::Gate`
    (`shared/specs/lumi/core/rust/gate/src/lib.rs:547`) for the life of the process, with a `GateStore` over the
    `gate` table and a `CredentialStore` (`:346-356`) over the verifier store (R-6a). The library's `Desk`
    (`tools/src/decide.rs:307-325`) is **not** used in P5c-1: it needs the library's `Records` over its own `Store`,
    its `Catalogue`, `Registry` and `HostData`, and this host's engine holds those in memory
    (`src-tauri/src/engine.rs:226`). Steps 9 to 12 are host code in `src-tauri/src/gate/` over the `action` table,
    calling these library functions and no other part of `decide.rs`:

    | Function | Signature (pinned library) | Used for |
    |---|---|---|
    | `Gate::start` | `fn start(credentials: C, store: S) -> Self` (`gate/src/lib.rs:566`) | start |
    | `Gate::state`, `decision_epoch`, `retry_after` | `fn state(&self) -> GateState` (`:598`); `fn decision_epoch(&self) -> u64` (`:621`); `fn retry_after(&self, now: u64) -> u64` (`:1211`) | the view (R-3a), step 12, the delay shown |
    | `Gate::authorize` | `fn authorize(&self, act: Act) -> Result<(), Refusal>` (`:837`) with `Act::ProposeCard`, `Act::ProtectedMutation` (`:412-437`) | steps 3 and 10 |
    | `Gate::stamp` | `fn stamp(&mut self, stamp: Stamp)` (`:694`); `Stamp { at, actor, action_id }` (`:242-249`) | names the actor before every act |
    | `Gate::confirm_at` | `fn confirm_at(&mut self, action_id: u64, subject: &str, value: &str, now: u64) -> Result<Confirmed, Refusal>` (`:1143`) | step 10; `subject` is the row's `before_digest`, `value` the PIN |
    | `Gate::begin_setup`, `open_enrollment`, `submit_enrollment`, `abandon_enrollment` | `:1015`, `:1028`, `:1045`, `:1070` | G1 to G4 |
    | `Gate::lock`, `unlock_at` | `fn lock(&mut self) -> Result<(), Refusal>` (`:1083`); `fn unlock_at(&mut self, value: &str, now: u64) -> Result<(), Refusal>` (`:1233`) | G5, G6 |
    | `Gate::start_recovery_by_administrator`, `complete_recovery` | `:1300`, `:1348` | G9 on the administrator's path, G10 (R-8.3) |
    | `Gate::events` | `fn events(&self) -> &[SecurityEvent]` (`:608`) | written to `security_event` after each call |
    | `card::canonical_json`, `before_digest`, `is_no_change` | `fn canonical_json(v: &Value) -> String` (`tools/src/card.rs:71`); `fn before_digest(current: &Value) -> String` (`:107`); `fn is_no_change(changes: &[Change]) -> bool` (`:112`) | the digest and step 6 |

    `Confirmed` has no public constructor and no `Clone` (`gate/src/lib.rs:502-517`), and the host function that
    performs steps 11 and 12 takes it by value: one accepted PIN confirms one card. `Desk` is taken up again in
    P5c-2. This host does not call `Ledger::confirm` (`host/src/policy.rs:889`), on which the specs session reports
    an open finding (it trusts the epoch its caller passes); a later cut that calls it passes only the gate's own
    current epoch (LIB-62 S-8).
*   **R-3a. Readers use a copy.** The gate sits behind one mutex. After every call that may change it, the holder
    writes a small copy (state, failure count, time of the last failure, decision epoch) into a second cell. `/gate`,
    Home's line, the refusal of R-5 and the fill's condition read the copy. The mutex is never held across an
    `await` or a wait for the person; the longest hold is R-13's (one verification, one read, one small
    transaction). `/lock` takes the mutex itself, so it waits at most for that.
*   **R-4. Kept across restarts.** The gate record (`gate/src/lib.rs:360-379`: state, enrollment marker, failure
    count, time of the last failure, grants, decision epoch) is written on every change and read at start (R-19.11).
    P5c issues no grant, so the `grants` member is always empty and has no column. A record that cannot be read is
    answered `None` from `GateStore::load_checked` (`:393`), which the library takes as the failure count at the
    limit (R-19.47; R-8a says what the person then sees). `GateStore::save` (`:389`) cannot return an error, so the
    host's store keeps a flag when a write failed; the holder reads it after each gate call, and an act whose record
    was not saved does not go on (`host.internal`).
*   **R-4a. The start sequence.** In this order, before any command is served:
    1.  Open the gate file. Read the verifier store, up to three times 200 ms apart when the read fails.
    2.  **An enrollment that did not finish.** `submit_enrollment` stores the verifier before the marker is saved
        (`gate/src/lib.rs:1047-1056`). When the gate row has no enrollment marker and the verifier store holds an
        entry, that entry belongs to no enrollment in force: the shell removes it. Without this the next
        `open_enrollment` would refuse for ever (`:1030-1033`, it requires `Missing`).
    3.  **A verifier that cannot be read (PROPOSED, D-13).** When the read still fails, the shell does not start the
        gate in this run: every act of the gate answers `host.verifier_unreadable`, Home says "The confirmation
        could not be read from Windows: changes are off until Casement is started again", and nothing is written to
        the gate row. The next start reads again. R-19.29 sends an unreadable verifier with a marker to
        `RECOVERY_REQUIRED`, a state the library never leaves by itself (`:578-593`); holding the refusal for one
        run instead keeps one failed read from forcing a new enrollment. It is recorded as a distance (question
        S-12), and it is stricter for the run: nothing can change.
    4.  `Gate::start`. The status it is given is therefore `Present` or `Missing` only. `Missing` with a marker is
        `RECOVERY_REQUIRED` (G7 or G8; R-8.3).
    5.  `UNINITIALIZED`: `begin_setup` (G1). `PIN_ENROLLMENT` found at start with no marker: `abandon_enrollment`
        (G4). `PIN_ENROLLMENT` with a marker (a recovery that stopped after G10) is read back as it is and Home
        shows the enrollment fields (`:580-582`).
    6.  The sweep of R-21, then the copy of R-3a.
*   **R-5. The states in this host.**

    | State | When | What the person sees |
    |---|---|---|
    | `UNINITIALIZED` | no gate record exists. The shell calls `begin_setup` at start, so this is not seen | nothing |
    | `INITIALIZATION_PENDING` | setup ran, the person has not enrolled | "Changes are off: set a PIN first", with the way to enroll (R-19.39) |
    | `PIN_ENROLLMENT` | inside the one call sequence of R-8.1, or after G10 | the enrollment fields |
    | `ACTIVE` | enrolled and unlocked | nothing, or "Changes on" in `/gate` |
    | `LOCKED` | the person locked (R-9) | "Changes locked" on Home and in the panel's header |
    | `RECOVERY_REQUIRED` | a marker exists and the verifier is gone from the verifier store (R-4a.4) | "The PIN was removed: changes are off. Set a new PIN" (R-8.3) |
    | `RECOVERY_IN_PROGRESS` | inside the one call sequence of R-8.3 only; found at start it is `abandon_recovery` (`:1365`, G11) | not seen |

    Outside `ACTIVE` a write call by hand is refused with the state's code (`Refusal::code`,
    `gate/src/lib.rs:292-310`; R-19.59). In `RECOVERY_REQUIRED` and `RECOVERY_IN_PROGRESS` starting a turn is
    refused `gate.recovery_required`, a read-only turn included: R-19.147 has no exception (LIB-62 S-10). That is
    the one thing of the gate that reaches a turn in P5c-1 (R-11a).

### The credential

*   **R-6. The credential is a PIN the person types, checked against an Argon2id verifier (PROPOSED, D-1; it is
    what the specification states).** One credential per installation. Format: digits only, at least 6, at most 12
    (section 9, R-19.117); the format is checked in the shell before anything is stored (R-19.41). The verifier is
    Argon2id (RFC 9106) over the value with a random salt of 16 bytes and the parameters t = 3, p = 4,
    m = 64 MiB, compared in constant time (R-19.45); the parameters are declared in the conformance reading. The
    crate is `argon2` 0.6.0, already built in this workspace for the vault (`shared/masterkey/Cargo.toml:20`,
    `shared/safe/Cargo.toml:31`). The value is never stored (R-19.41): the shell holds it in memory that is wiped
    when dropped, for one call.
*   **R-6a. Where the verifier rests (PROPOSED, D-1; needs the operator's word).** In one Windows Credential
    Manager entry of this Windows user, a **new** target named after the pattern of the vault's
    (`src-tauri/src/vault/labels.rs:11`): `InovaCC.Casement.Gate.Verifier`. It holds the verifier's encoded text
    (algorithm, parameters, salt, result) and nothing else. Why there, from the text: the enrollment marker and the
    failure count are kept "outside the credential store" (R-19.29, R-19.47), so the verifier cannot rest in the
    gate file beside them; recovery is reachable "in the OS user's own credential store"
    (`spec/19-authorization.md:207`), and the administrator's last-resort path "is removing the verifier from the
    protected store" (`:217-218`). The text names that store and does not say with a MUST that it is the operating
    system's (question S-11); a file of the shell's own would also be outside the gate file, and is the alternative
    of D-1. The shell reaches the entry through the store type the vault already has (`CredentialManager`,
    `src-tauri/src/vault/store.rs:15-27`, used at `vault/donor.rs:421`), behind a trait of the gate's own
    (`Verifiers`: read, write, remove), so tests run on a store in memory. **No build writes this target before the
    operator's word.**
*   **R-7. Where the PIN is typed, and where it never goes.** Only in a PIN field the shell's own front end draws
    for one act the person started: enrollment, unlock and recovery on Home (the `main` webview), a card's decision
    on the card (the `lumi` webview). Never the Lumi message box, never a reply to Lumi, never a page (R-19.40,
    R-19.110). The field is a password input that shows nothing back, is emptied when the act is sent and before
    its answer arrives, and is never kept in the front end's state or storage. The value travels once, as the
    argument of one command (`gate_enroll`, `gate_unlock`, `gate_recover`, `card_decide`), each of which checks the
    label of the webview that called it; the shell wipes it after the one gate call. No tool, runtime, page, model
    request, step, event, audit row or line of standard error carries the value, its length or anything derived
    from it (R-19.43, R-19.54); the four commands write no argument to any log. A failed verification starts no
    model turn and tells the model nothing (R-19.112). A request that carries something offered as the credential
    by any other way is refused `gate.remote_refused` unchecked (R-19.44); in P5c-1 no such way exists, because no
    tool has such an argument.
*   **R-7a. One at a time.** The four commands that take a value share one flag, taken on entry and given back by a
    guard when the command returns, however it returns. A second one meanwhile answers `host.decision_open` and its
    value is wiped unread. `/lock` does not take the flag: locking is always possible (R-9).
*   **R-8. Enrollment, rotation, removal, loss.**
    1.  **Enrollment (G1 to G3), in P5c-1.** The person opens "Set a PIN" on Home, reads one paragraph (what the
        PIN is asked for; that it is not the Windows PIN; what to do when it is forgotten, R-8.3), types the PIN
        twice and presses. `gate_enroll(value, again)`, from `main` only: the two differ → `host.values_differ`,
        nothing called; the format fails → `host.format_refused`, nothing called. Then, under the mutex:
        `stamp(Person)`; `open_enrollment()`; `submit_enrollment(value, now)`, in which the credential store derives
        and writes the verifier; write the events; update the copy. A store that fails gives G4 by the library
        (`gate/src/lib.rs:1057-1065`) and `host.enrollment_failed`. One submitted value enrolls (G3, R-19.18;
        LIB-62 S-6); the second field is this host's guard against a mistyped PIN and is compared in the shell.
    2.  **Rotation (R-19.48, R-19.49) and removal (G12): not in P5c-1.** `rotate_at` (`:963`) and
        `remove_credential_at` (`:1382`) are called by no surface of this cut. R-19.113 asks a place for each on the
        host's surface; their absence is a distance of P5c-1, recorded in the as-built reading and closed in P5c-2.
    3.  **A forgotten PIN, and a removed verifier: the administrator's path, in P5c-1.** There is no "I forgot"
        control in this cut: the person's path of R-19.50 needs the operating system's own credential prompt
        (`declare_lost(OsPrompt)`, `:1256`; `start_recovery(OsPrompt)`, `:1325`) and arrives in P5c-2 with it. What
        P5c-1 has is the path R-19.52 requires every host to document, and it is said in words on Home: **the
        person deletes the entry `InovaCC.Casement.Gate.Verifier` in Windows' Credential Manager, with his own
        hands, and starts Casement again.** The start finds a marker and no verifier and enters `RECOVERY_REQUIRED`
        (R-4a.4). Home then shows two PIN fields and "Set a new PIN". `gate_recover(value, again)`, from `main`
        only, after the same two checks as enrollment, under the mutex: `stamp(Admin)`;
        `start_recovery_by_administrator()` (it requires `Missing`, `:1300-1303`); every `proposed` row becomes
        `refused` with `gate.recovery_required` (R-19.51); `complete_recovery()`; `stamp(Person)`;
        `submit_enrollment(value, now)`. Nothing else is deleted. Without this part a forgotten PIN, or a verifier
        lost with the Windows profile, would leave changes off for good, which is why it is in the cut. Until the
        person does this, a forgotten PIN means exactly: no card can be confirmed, a lock cannot be ended, and
        everything that reads keeps working.
*   **R-8a. Failed attempts.** Counted and delayed by the library as R-19.46 and R-19.47 say: every wrong PIN on
    any surface that verifies (a card, an unlock) adds one; after 5 consecutive failures the delay is 30 s from the
    last failure, doubled per further failure, at most 300 s (`THROTTLE_AFTER`, `THROTTLE_BASE_S`, `THROTTLE_MAX_S`,
    `gate/src/lib.rs:18-23`); an accepted PIN resets the count. The shell does not decide the delay itself: a value
    presented inside the delay goes to the library, which answers `gate.throttled` with the seconds and neither
    verifies nor counts it (`:1167-1185`; R-19.42). The surface shows `retry_after(now)` as text beside the field.
    **A gate row that could not be read:** the library holds the count at the limit and `retry_after` then answers
    the full delay whatever the time, until one presentation is made (`:1161-1166`, `:1212-1226`). The surface says
    so in words ("the count of failed tries could not be read: the next try starts a wait of 30 s") and does not
    disable the field; that one presentation is answered `gate.throttled` and starts the real delay. The delay is
    not claimed to resist a process that can rewrite the gate file (threat model).

### The lock

*   **R-9. Locking.** The person locks with `/lock` in the panel or a control on Home (G5; `Gate::lock`). Nothing
    else locks: not a timer, not the vault's state, not a hidden window, not a wrong PIN (R-19.21). On lock the
    decision epoch advances (`gate/src/lib.rs:612-621`) and pending cards stay `proposed` and cannot be confirmed
    (R-19.20). A card whose decision is being taken when the lock arrives: R-13 holds the gate's mutex from the
    check of the state to the update that makes the row `applying`, and `lock` waits for the same mutex, so the
    lock lands either before (the decision answers `gate.locked`, the PIN is not verified, the row stays
    `proposed`) or after (the row is `applying` and its one execute completes: R-19.20 voids only a decision "not
    yet `applying`"). The tray gains no entry in P5c-1.
*   **R-10. What "Changes locked" does, and unlocking.** The lock is named "Changes locked" on every surface, never
    "Locked" alone. It stops two things: proposing a change and confirming a card (`gate.locked`). It hides nothing
    and closes nothing: tabs, pages, read tools, `/postings`, `/history`, `/cards`, the vault and Home stay as they
    are; declining a card and `stop` stay one press each (section 4.10, R-19.143). By the words of `19` and `10`
    that is within the text: read turns continue "under the locked display rules of `10` section 3" (R-19.14), and
    a host whose screens mask nothing while locked masks nothing in a result (R-02.44; LIB-62 S-4). Whether a lock
    that hides nothing is what the operator wants is D-15. Unlocking is the PIN, typed in the field Home shows
    while locked (G6): `gate_unlock(value)`, from `main` only; under the mutex `stamp(Person)`,
    `unlock_at(value, now)`. The panel's header shows the state as text and has no field.

### A card, from proposal to final state

The sixteen steps of R-19.55, with the process that does each, for the first tool. "Shell" is `casement.exe`;
"runtime" is `casement-worker.exe --domain=<id>`.

```text
 /tools call (the person)     shell                                   runtime            broker
        |  write tool call      |                                        |                 |
        |---------------------->| 1-3 find the tool, gate ACTIVE, step   |                 |
        |                       |---- prepare(args), corr = step id ---->| shape only      |
        |                       |<--- resolved args ---------------------|                 |
        |                       |==== shell_read: the row, whole ========================>|
        |                       | 4-8 lines, digest, impact, row `proposed`, card          |
        |<-- "awaits the person, nothing changed"                        |                 |
        |                                                                                  |
   person types the PIN on the  | 9 the whole-file copy exists, step     |                 |
   card and presses             | -- gate mutex taken -------------------------------------|
        |---------------------->| 10 authorize, confirm_at -> Confirmed  |                 |
        |                       |==== 11 shell_read again, compare the digest ============>|
        |                       | 12 epoch; snapshot + row `applying`, one transaction     |
        |                       | -- gate mutex given back --------------------------------|
        |                       | step card.execute; clear(id, op, params) ===============>| one cleared write
        |                       |---- 13 execute(cleared params), corr = action id ------->|
        |                       |                                        |-- store ask --->| under the file's lock:
        |                       |<--- reply, or the deadline ------------|                 | consume, compare, write
        |                       |==== withdraw(id), release(id): same lock ===============>| the id is dead
        |                       |==== 14 shell_read + the audit row =====================>|
        |                       | 15-16 final state, events, the card
```

*   **R-11. Steps 1 to 8, in the call that proposed.** The shell finds the write tool in the registry, refuses
    outside `ACTIVE` with the state's code (`authorize(Act::ProposeCard)`), and asks the runtime to **prepare** with
    the step's id as the correlation id, admitted and given back as a read is today (`tools.rs:54-74`, `:184`). In
    this cut prepare only checks the arguments' shape and answers the resolved arguments. The shell then reads the
    record itself: `Broker::shell_read` (`crates/broker/src/lib.rs:237`) with the store crate's new
    `saved_row(conn, row)`, which returns the row whole (`row`, `source`, `source_id`, `profile`, `title`,
    `company`, `place`, `saved_at`, `link`: the columns of `stores/jobs/src/lib.rs:17-28`) or nothing
    (`not_found`). From that row the shell builds the one change line, computes `before_digest` (R-11b), takes the
    impact from its own table (R-14), writes the action row `proposed` and shows the card. The caller is told that
    the change awaits the person and that nothing changed. A preparation with no differing line is refused
    `no_change` (R-19.62); a delete of a row that exists always has one.
*   **R-11a. Not in a turn yet.** In P5c-1 a write tool is proposed only by `/tools call`. The engine's catalogue
    keeps leaving write tools out (`tools.rs:402`, `:430`) and the constant at `engine.rs:286` stays as it is: the
    model is offered no write tool. One thing of the gate reaches a turn: where a turn is started, the shell reads
    the gate's copy and refuses the start with `gate.recovery_required` in the two recovery states (R-5; R-19.147).
    P5c-2 replaces the constant with the gate's copy and adds write entries only in `ACTIVE` (R-19.13;
    `Gate::may_declare_write_tools`, `gate/src/lib.rs:831`; the engine already drops write entries outside
    `ACTIVE`, `turn/src/engine.rs:645-647`).
*   **R-11b. The digest.** `before_digest` is the lowercase hex SHA-256 of the canonical JSON (members in key order,
    no whitespace) of the whole row as an object: the definition of `tools/src/card.rs:71-109`. The store crate
    computes it (`digest(&SavedRow)`), because the same value is compared inside the write (R-18a) and the store
    crate links no part of the library; a test in the shell proves that the store crate's value and the library's
    `before_digest` agree on a seeded row.
*   **R-12. Where a card is decided.** In the `lumi` webview, on the card. `card_decide` and `card_decline` accept
    a call only from the webview labelled `lumi` (the check of `src-tauri/src/vault/mod.rs:333`), and are not
    tools: the catalogue has no entry that reaches them. `card_decide` takes the action id and the PIN;
    `card_decline` takes the action id. A page webview has no IPC capability
    (`src-tauri/capabilities/default.json:5-8` lists `main` and `lumi`); the label check inside the command is the
    control, because `core:default` does not gate an application's own commands. The card's title carries its id
    ("Forget a saved posting · ac-7") and the PIN field's label names the act and the card ("PIN to forget 1 saved
    posting (card ac-7)"), written by the shell from its own table and the row's ids and counts, never from a
    title, a link or any text from outside the shell. Each card has its own field, so with two cards on screen the
    person types on the card he read.
*   **R-12a. Lines are text.** A line's `from` holds the title, the company, the place, the link and the saving time
    the shell read. They are what a publisher wrote, so the shell passes them through the two passes a reading list
    gets today (`packs::spaced`, `tools.rs:375`; `visible`, `tools.rs:355-362`) and the panel draws them as text
    nodes, never as markup and never as a link that can be pressed.
*   **R-12b. Declining.** `card_decline` is one conditional update that names `proposed` (`cancelled`); when no row
    changed it answers `gate.action_not_pending` and writes nothing. It asks no PIN and works in every gate state
    (R-19.143).
*   **R-13. Steps 9 to 12.** A high-impact card asks the PIN (R-19.111). `card_decide` is an `async` command whose
    work runs on a blocking thread; it does, in order, stopping at the first that fails:

    | # | Check | Code when it fails | Row afterwards |
    |---|---|---|---|
    | 1 | no other value-taking command is running (R-7a) | `host.decision_open` | unchanged |
    | 2 | a value was sent | `gate.required` ("step 10, high impact and no credential", `spec/19-authorization.md:776`) | unchanged |
    | 3 | the row exists and is `proposed` | `gate.action_not_pending` (R-19.80) | unchanged |
    | 4 | the row is not older than 7 days | `gate.proposal_expired` (R-19.84) | `refused` |
    | 5 | the main window is shown and not minimised (ST-33) | `host.window_hidden` | unchanged; the card waits |
    | 6 | the domain's whole-file copy exists, or is made now (R-17a) | `snapshot.failed` | unchanged |
    | 7 | a step `card.confirm` is recorded (R-22a) | `presence.step_unrecorded` | unchanged |
    | — | **the gate's mutex is taken** | | |
    | 8 | `authorize(Act::ProtectedMutation)` | `gate.locked`, `gate.not_enrolled`, `gate.recovery_required` | unchanged; the PIN is not verified |
    | 9 | `E = decision_epoch()`; `stamp(Person, action id)`; `confirm_at(id, before_digest, value, now)`; the value is wiped | `gate.wrong` (counted), `gate.throttled` (not counted) | unchanged |
    | 10 | step 11 (R-16): the shell's read and the digest | `gate.action_stale` | `refused` |
    | 11 | step 12 (R-17): `Confirmed::epoch() == E == decision_epoch()` and the state is `ACTIVE` | `gate.decision_void` (R-19.70) | `refused` |
    | 12 | step 12: one transaction in the gate file inserts the snapshot and updates the row `proposed` → `applying` | `snapshot.failed`; no row updated: `gate.action_not_pending` | unchanged (the transaction is undone) |
    | — | **the gate's mutex is given back** | | |

    Check 11 cannot fail while the mutex is held; it is kept because the library binds a decision to its epoch
    (R-19.66) and a later change of this code must not lose the check. On success the row is `applying` and R-19
    goes on. A low-impact card (a press, `authorize` and no PIN) is specified with the first low-impact tool;
    P5c-1 has none.
*   **R-14. Impact is the shell's.** The shell's own table says low or high for each write tool of each contract. A
    write tool the table does not list is high. A tool that deletes is high. `saved_posting_forget` is high.
*   **R-15. One card per call.** A call by hand proposes at most one row. A second call over the same record becomes
    a second card, and the second to reach step 11 answers `gate.action_stale` (R-19.81).
*   **R-16. Step 11, revalidation.** The shell reads the row again with `shell_read` and computes its digest. The
    row gone, or a different digest, refuses `gate.action_stale` and the action row ends `refused`
    (`tools/src/decide.rs:535-538`); the person proposes again and reads the lines as they are now. The stored
    arguments are compared with themselves re-resolved, which for `{row}` is equality (`gate.action_invalid`
    otherwise). The runtime's prepare is not asked again in this cut: it adds nothing the shell does not read. The
    `Confirmed` is consumed by the function that does steps 11 and 12 and is never reused (R-19.69).
*   **R-17. Step 12, the snapshot, and the order after it.** The snapshot is the whole row of step 11 as canonical
    JSON, with its digest and the action id. It is the snapshot R-19.71 asks before an operation that mutates, and
    the row records it (R-19.77); no word of the text requires a restore surface (LIB-62 S-7). A body larger than
    256 KiB is refused `snapshot.failed`. The snapshot's insert and the row's update to `applying` are **one
    transaction** of the gate file (`synchronous = FULL`, R-22): after a crash either both exist or neither, so a
    row is never `applying` without its snapshot and nothing executes without one (R-19.72). The fixed order of a
    decision, and what a failure at each point leaves:

    | Order | Act | A failure leaves |
    |---|---|---|
    | 1 | the whole-file copy (R-17a; R-13 check 6) | the row `proposed`; `snapshot.failed` |
    | 2 | the PIN, the re-read, the epoch (R-13 checks 8 to 11) | as R-13 says |
    | 3 | snapshot + `proposed` → `applying`, one transaction | the row `proposed`; `snapshot.failed` |
    | 4 | the step `card.execute` is recorded | the row `failed`, `verified = false`, `presence.step_unrecorded`; nothing was cleared or sent |
    | 5 | `Broker::clear` | the row `failed`, `verified = false`, `host.action_failed`; nothing was sent |
    | 6 | execute, then R-20 | as R-20 says |

    From point 4 on the row is never `proposed` again and the card cannot be decided twice.
*   **R-17a. The whole-file copy before the first real change.** Before the first execute this application ever
    sends for a domain, the shell makes one copy of that domain's whole file with the mechanism the broker uses
    before a migration (`VACUUM INTO`, `crates/broker/src/lib.rs:284-287`), at
    `<app data>\data\jobs.sqlite.before-first-change`. `Broker::copy_once` does it in this order: a file with
    the final name exists → nothing to do; remove a leftover `…before-first-change.tmp`; `VACUUM INTO` that
    temporary name in the same folder; open the result and run `PRAGMA quick_check`; rename it to the final name.
    A copy that a crash cut short is therefore never taken for the copy: it has the temporary name and is removed
    at the next attempt. The copy is automatic, made once, never removed by the application, and its path is shown
    on the card's final state and in `/gate`. A copy that cannot be made or does not pass the check refuses
    `snapshot.failed`, the row stays `proposed` and nothing executes.
*   **R-18. Clearing the write.** After the `card.execute` step the shell calls the broker:

    | Function (new) | Signature | Does |
    |---|---|---|
    | `Broker::clear` | `fn clear(&self, domain: &str, operation: &str, id: &str, params: &Value) -> Result<(), ErrorBody>` | records one cleared write under `id` and admits `id` for `domain` |
    | `Broker::withdraw` | `fn withdraw(&self, id: &str) -> bool` | removes the cleared write; `true` when it was still unused (no write was admitted under it) |
    | `Broker::audit_of` | `fn audit_of(&self, domain: &str, corr: &str) -> Result<Vec<AuditRow>, String>` | the audit rows of one correlation id |
    | `Broker::copy_once` | `fn copy_once(&self, domain: &str, suffix: &str) -> Result<PathBuf, String>` | R-17a |

    The existing `Broker::release(corr)` (`crates/broker/src/lib.rs:135`) keeps its name and its meaning: the
    request the id was issued for is over. `clear` refuses: an empty id (`unrecorded`); a domain with no store
    (`unauthorized`); an operation that is not one of that domain's operations marked `write: true`
    (`unsupported`); an id that is admitted or cleared already (`conflict`). The cleared writes live in memory
    beside `admitted` (`crates/broker/src/lib.rs:102`); none survives a restart.

    **One lock covers the admission and the write.** Today `ask` checks the id (`caused`, `:177`) under the
    `admitted` lock, lets it go, and only later takes the lock on the open files inside `with` (`:144`, `:189`): a
    write could pass its checks, wait for the files' lock, and land after the shell had taken the id back. So, for
    an operation marked `write`, `ask` does checks 2 and 4 to 6 below, and the removal of the cleared write,
    **inside the `with` closure, holding the files' lock**, immediately before it opens the transaction; and
    `withdraw` and `release` take the files' lock first and the `admitted` lock second (the one order everywhere).
    When `withdraw` returns, a write under that id has either finished, committed or refused, or will never be
    admitted.

    | Order | Check | Code |
    |---|---|---|
    | 1 | the domain has a store (today, `:176`) | `unauthorized` |
    | 2 | the id is in flight for this domain (today's `caused`; for a write, repeated under the files' lock) | `unrecorded`, `unauthorized` |
    | 3 | the operation is one of the domain's (today, `:179-186`) | `unauthorized`, `unsupported` |
    | 4 | a write: a cleared write exists under this id; it is removed here | `unauthorized` |
    | 5 | a write: its operation is the cleared one | `unauthorized` |
    | 6 | a write: the canonical JSON of its parameters equals the cleared one | `conflict` |

    The cleared write is removed at check 4 whatever checks 5 and 6 and the transaction then answer: a second write
    under the id finds none (`unauthorized`). A read under the id passes as a read does today. Every other write,
    under any id, answers `unauthorized`; today's broker test that writes under a plain admitted id
    (`crates/broker/src/lib.rs:372-381`) changes to clear first.
*   **R-18a. The digest is a precondition of the write.** The cleared parameters of `saved_postings.forget` are
    `{"row": N, "before_digest": "<64 hex>"}`. Inside the transaction `ask` already opens (`:190`) the store
    operation reads the row whole, computes its digest and compares: no row is `not_found`; a different digest is
    `conflict`; either leaves nothing written and no audit row (`:193-194`). Only then it deletes and answers
    `{"rows": 1}`. So the row deleted is the row whose content the person read, even if it changed after step 11.
    A row id reused by SQLite for another posting (the table's key is a plain `INTEGER PRIMARY KEY`,
    `stores/jobs/src/lib.rs:18`) fails the same comparison.
*   **R-19. Step 13, execute.** The shell sends the runtime **execute** with exactly the cleared parameters as its
    body and the action id (`ac-<n>`) as the correlation id, once, within the call deadline (`tools.rs:46`). The
    runtime forwards them as the `store` ask's `params` (`src-tauri/src/stores.rs:71-73`). The shell never sends
    execute again for that row, whatever it then observes (R-19.74, R-19.75, R-19.76; LIB-62 S-9: never retry).
*   **R-20. Steps 14 to 16: the id dies first, then the shell looks.** When execute answers, fails or reaches its
    deadline, the shell first calls `withdraw(id)` and `release(id)`. Because both take the lock a write runs under
    (R-18), nothing can land after them: a later `store` ask under the id is `unrecorded`
    (`crates/broker/src/lib.rs:163-164`). Then the shell observes, by itself, with `saved_row` and `audit_of`:

    | # | The shell saw | Row | `verified` | Code |
    |---|---|---|---|---|
    | 1 | execute answered ok; `withdraw` was `false`; exactly one audit row for the id, of this operation, `write`, `rows == 1`; the posting is gone | `applied` | `true` | none |
    | 2 | execute answered ok and any of the other three is not so | `failed` | what `saved_row` says: gone `true`, present `false` | `host.action_failed` |
    | 3 | execute did not answer ok; **`withdraw` was `true`** (no write was admitted); no audit row | `failed` | `false`: nothing changed and nothing can still change | `host.action_failed` |
    | 4 | execute did not answer ok; `withdraw` was `false`; no audit row (the write was admitted and the store refused it, R-18a) | `failed` | what `saved_row` says | `host.action_failed` |
    | 5 | execute did not answer ok; the audit row is there with `rows == 1` and the posting is gone | `failed` (PROPOSED, D-14) | `true`: the card says the change was made and its answer was lost | `host.action_failed` |

    Row 5: the text has the member for what was observed (`verified: true` is owed, R-19.75, R-19.76) and no word
    for the status when the answer was lost (LIB-62 S-9). `failed` is the reading of step 13 and is kept as
    proposed; the operator decides (D-14). In every row nothing is retried. The action row records the decision
    time, the form (`credential`), the snapshot's id, `verified` and the code. The card shows the final state.
*   **R-21. Start.** A row found `applying` at start is marked `failed` with `host.interrupted`, keeps its snapshot
    and is never executed again; the card says the effect is unknown (R-19.79). By R-17 such a row always has its
    snapshot. A `proposed` row older than 7 days is refused `gate.proposal_expired` when a decide, a listing or a
    start finds it (R-19.84). No write is cleared at start: the broker's cleared writes are memory.
*   **R-22. The gate file.** `<app local data>\gate\gate.sqlite`, beside `history\history.sqlite`
    (`src-tauri/src/history.rs:461`), opened by the shell alone, with `synchronous = FULL` and a write-ahead log as
    the history has (`history.rs:148-149`). It is a file of its own because of what the history promises: "What is
    never stored: an argument, a result, a prompt, page text, an address or a title" (`history.rs:15`). A card's
    lines and a snapshot hold titles and links. They are the person's own records, kept for the person, so they live
    in the gate file and the history's sentence stays true as written. No tool reads the gate file and nothing of it
    enters a model request; `/cards` shows it to the person. The verifier is not in it (R-6a).

    ```sql
    CREATE TABLE IF NOT EXISTS gate (
        id                INTEGER PRIMARY KEY CHECK (id = 1),
        state             TEXT,               -- GateState::as_text; NULL when setup never ran
        enrollment_marker INTEGER,            -- seconds; R-19.29
        failures          INTEGER NOT NULL DEFAULT 0,
        last_failure_at   INTEGER,            -- seconds
        decision_epoch    INTEGER NOT NULL DEFAULT 0
    );
    CREATE TABLE IF NOT EXISTS action (
        id               INTEGER PRIMARY KEY AUTOINCREMENT,  -- the library's u64; written `ac-<id>`
        domain           TEXT NOT NULL,
        tool             TEXT NOT NULL,
        operation        TEXT NOT NULL,       -- the stored operation
        arguments        TEXT NOT NULL,       -- canonical JSON of the resolved arguments
        before_digest    TEXT NOT NULL,
        manifest_version INTEGER NOT NULL,    -- registry::VERSION when proposed
        lines            TEXT NOT NULL,       -- JSON array of {field, item, from, to}
        target           TEXT,
        impact           TEXT NOT NULL,       -- low | high
        proposed_by      TEXT NOT NULL,       -- person
        status           TEXT NOT NULL,       -- proposed | applying | applied | failed | cancelled | refused
        proposed_at      TEXT NOT NULL,       -- RFC 3339 UTC, milliseconds (history::stamp)
        proposing_step   TEXT NOT NULL,       -- st-<n> of history.sqlite
        decided_at       TEXT,
        form             TEXT,                -- credential | press
        snapshot         INTEGER REFERENCES snapshot(id),
        ended_at         TEXT,
        verified         INTEGER,             -- 1, 0 or NULL
        code             TEXT
    );
    CREATE TABLE IF NOT EXISTS snapshot (
        id       INTEGER PRIMARY KEY AUTOINCREMENT,          -- written `sn-<id>`
        action   INTEGER NOT NULL REFERENCES action(id),
        taken_at TEXT NOT NULL,
        domain   TEXT NOT NULL,
        kind     TEXT NOT NULL,               -- saved-posting
        digest   TEXT NOT NULL,
        body     TEXT NOT NULL                -- canonical JSON of the whole record, at most 256 KiB
    );
    CREATE TABLE IF NOT EXISTS security_event (
        seq           INTEGER PRIMARY KEY AUTOINCREMENT,
        at            TEXT NOT NULL,          -- RFC 3339 UTC, from the event's seconds
        surface       TEXT NOT NULL,          -- Surface::as_text
        actor         TEXT NOT NULL,          -- Actor::as_text
        outcome       TEXT NOT NULL,          -- Outcome::as_text
        counter       INTEGER,
        action        INTEGER,
        transition    TEXT,
        retry_after_s INTEGER,
        form          TEXT
    );
    CREATE INDEX IF NOT EXISTS action_by_status ON action(status, proposed_at);
    ```

    The `security_event` columns are the members of the library's `SecurityEvent` that are not deprecated
    (`gate/src/lib.rs:207-237`); `grant_id` has no column because P5c issues no grant.

    **Ids.** An action's id is an integer, the `u64` the library's `confirm_at` takes; it is written `ac-<n>`
    wherever a person or the broker reads it, and `ac-<n>` is the correlation id of execute. `AUTOINCREMENT` means an
    id is never used twice. The prefixes `ep-`, `st-` (`history.rs:180-185`) and `ac-` keep the three kinds of id
    apart in the broker's maps.

    **Retention.** A snapshot is never pruned while no restore surface exists, and an action row that has a snapshot
    is kept with it. An action row with no snapshot (`cancelled`, `refused`) is removed 30 days after it ended, the
    history's own number (`history.rs:35`). Security events and the gate row are not pruned in P5c (a retention for
    the events is D-11). The whole-file copy of R-17a is never removed.
*   **R-22a. What the history gains, and `/history`.** The history keeps steps and counts, as today:

    | Act | Episode (`kind`, `origin`, `title_key`) | Steps (`label`) | Step status and counts |
    |---|---|---|---|
    | `/tools call` of a write tool | `request`, `person`, the tool's name (as today, `tools.rs:508`) | the tool's name | proposed: `ok`, `{"action": "ac-7", "lines": 1}`; refused: `failed` with the code |
    | `card_decide` | `decision`, `person`, the tool's name | `card.confirm`, then `card.execute` | `card.confirm`: `ok` or `failed` with the code of R-13. `card.execute`: begun after the row is `applying` and before `clear`; `ok` with `{"action": "ac-7", "rows": 1, "verified": true}`, or `failed` with `host.action_failed` and the same members |
    | `card_decline` | `decision`, `person`, the tool's name | `card.decline` | `ok`, `{"action": "ac-7"}` |

    A step has three statuses today, `running`, `ok` and `failed` (`history.rs:438-442`), and gains none: a proposal
    is an `ok` step whose counts carry `action`. A step that cannot be recorded stops the act as R-13 and R-17 say.
    `/history` (`History::list`, `history.rs:271`; `src/history.ts`) prints, for a step whose counts hold `action`,
    the action's id and "see /cards ac-7". It prints no line of a card: the lines are in the gate file and `/cards`
    shows them. Enrollment, unlock, lock and recovery write security events and no step.
*   **R-22b. How a proposal travels, and how `gate.*` codes reach the person.** `route` is not changed: it still
    refuses a write tool (`tools.rs:167-168`), and the test that pins it stays true (`tools.rs:693`). `call_by_hand`
    (`tools.rs:503`) gains one branch: a tool found among the registry's write tools goes to a new
    `gate::cards::propose`, which answers one of three:

    ```text
    Proposed { action: "ac-7", card: {...} }   -> the panel draws the card; the step ends ok
    Refused  { code: "gate.locked", detail }   -> "`saved_posting_forget` was not proposed (gate.locked): <detail>"
    Unrecorded(reason)                         -> as today: nothing was asked
    ```

    A `gate.*` code is never an `ipc::Code` and never passes `tool_code` (`tools.rs:215-222`), which maps the
    broker's and the runtime's refusals: `propose` and `card_decide` return the code as text the shell wrote, with a
    detail the shell wrote. A refusal of the prepare request keeps today's path (`worded`, `tool_code`). `/cards`
    lists the rows that wait, newest first, and `/cards ac-7` shows one with its lines and final state.
*   **R-22c. This host's own codes.** `host.decision_open`, `host.window_hidden`, `host.values_differ`,
    `host.format_refused`, `host.enrollment_failed`, `host.verifier_unreadable`, `host.action_failed`,
    `host.interrupted`, `host.internal`. Every other code above is the library's or the specification's.
*   **R-23. The window hidden.** A proposal made while the window is hidden is written `proposed` and waits;
    `card_decide` answers `host.window_hidden`. In P5c-1 a proposal exists only after the person typed a command in
    the panel, so the window is shown; the tray's waiting text and the listing on return (CUJ 4 of the umbrella) are P5c-2. A confirmed row whose execute is in flight when the window is hidden
    completes.

### The contract of the first write tool

Names and shapes, in `contracts/jobs/src/lib.rs`:

| Thing | Constant | Value |
|---|---|---|
| The tool | `SAVED_FORGET_TOOL` | `saved_posting_forget` |
| The prepare request | `SAVED_FORGET_PREPARE` | `postings.saved.forget.prepare` |
| The execute request | `SAVED_FORGET_EXECUTE` | `postings.saved.forget.execute` |
| The stored operation | `SAVED_FORGET` | `saved_postings.forget`, `write: true` |

```text
tool arguments (neutral form, as tool_parameters writes them):
    { "row": { "type": "integer", "required": true, "description": "The `row` of one saved posting, as saved_postings_list shows it." } }
prepare   body { "row": 41 }                                  answer { "arguments": { "row": 41 } }
execute   body { "row": 41, "before_digest": "<64 hex>" }      answer { "rows": 1 }
operation params { "row": 41, "before_digest": "<64 hex>" }    result { "rows": 1 }
```

Every body is `deny_unknown_fields`, as the contract's types are today.

*   **R-39. The argument is `row`, and the listing shows it.** `SavedPosting` has no id a person can see
    (`contracts/jobs/src/lib.rs:284-291`), and `link` cannot be the key: it may be absent (`Option<String>`,
    `:290`) and the store does not make it unique (the unique pair is `source`, `source_id`,
    `stores/jobs/src/lib.rs:27`). So `SavedPosting` gains `row: i64`, the store's primary key, which the page
    statement already selects and then drops (`stores/jobs/src/lib.rs:92`, `:105`). `/postings`
    (`src/postings.ts`) and `/tools call saved_postings_list` print it beside each posting. The import's
    `Imported.posting` (`stores/jobs/src/lib.rs:110-116`) carries the member too; the insert does not write it
    (`:155`), and the import sets it to 0. The contract's tests that spell a posting change with it
    (`contracts/jobs/src/lib.rs:311`, `:330`, `:340`).
*   **R-40. A write tool has its own declaration.** `ToolDeclaration` describes a read: one `request`, and mandatory
    `items`, `total`, `item_fields` and `listing` (`contracts/jobs/src/lib.rs:67-100`). A write tool has none of
    those. So the contract gains a second type and a second list, and `TOOLS` is left as it is:

    ```text
    WriteDeclaration { name, description, prepare, execute, operation, kinds, label: (en, pt), card_title: (en, pt) }
    WRITE_TOOLS: &[WriteDeclaration]
    ```

    The shell's registry (`src-tauri/src/registry.rs`) gains `write_tools()` and `write_tool(name)` beside `tools()`
    and `tool(name)`; `/tools` lists both, the new ones with class `write`.
*   **R-41. Tests that pin today's state, and what happens to each.**

    | Test | Says today | In P5c-1 |
    |---|---|---|
    | `contracts/jobs/src/lib.rs:357` | `TOOLS` is the three read tools | stays true (`WRITE_TOOLS` is another list) |
    | `contracts/jobs/src/lib.rs:359` | no tool of `TOOLS` writes | stays true |
    | `contracts/jobs/src/lib.rs:432` | the one stored operation is a read | changes: two operations, one `write: true`; a new test says every `WRITE_TOOLS` entry names two requests and one operation marked `write` |
    | `stores/jobs/src/lib.rs:245` | `saved_postings.delete` is unknown | stays true: the operation is named `saved_postings.forget` |
    | `src-tauri/src/stores.rs:163` | `saved_postings.delete` is unsupported | stays true |
    | `src-tauri/src/tools.rs:693` | `route` refuses a write tool | stays true (R-22b) |
    | `crates/broker/src/lib.rs:372-381` | a write runs under an admitted id | changes: the write is cleared first; a new test shows the same write refused when it is not |

### The secret form (ST-31) — P5c-3

*   **R-24. A surface of the shell.** The form is drawn in the `main` webview (Home), never in the `lumi` panel's
    composer and never in a page. Its fields are those of the library's registry of secret resources
    (`host/src/secret_form.rs:9`): one resource per site that declares a sign-in, `site:<site id>`, with the fields
    the site's pack declares (R-29). A `password` field never echoes; every field is cleared after one submission
    and never shows a value back (R-10.57).
*   **R-25. One path.** The values go from the form's command to `Vault::put_entry`
    (`src-tauri/src/vault/vault.rs:611`) through the library's `submit` (`secret_form.rs:13`) and to nothing else.
    The command accepts a call only from `main`. A step may hold the resource id, the field ids, the outcome and the
    time (R-10.58).
*   **R-26. Who opens it.** The person, from Home ("Saved sign-ins") with no turn and no model. The fixed tool
    `open_secret_form` opens it in a turn the person started; in a turn labelled by untrusted content, and in any
    turn the person did not start, it leaves a suggestion the person opens with one press, and the panel says who
    asked (R-10.59). Storing through the form takes no card.
*   **R-27. Listing and removing.** Home lists the sites that have an entry and the ids of their fields
    (`Vault::sites`, `vault.rs:669`), never a value. Removing an entry is the person's press on Home and the PIN (it
    deletes kept data, R-19.1). Showing a stored value back is not offered in P5c.
*   **R-28. No value on the pipe.** No runtime's registry entry lists `secret` among what it may ask the shell
    (`platform-architecture.md:214-216`) in P5c, and the architecture test (`crates/ipc/tests/architecture.rs`)
    gains a rule that no contract declares it.

### Sign-in fill (ST-32) — P5c-4

*   **R-29. A site declares its form.** A pack's manifest may hold a `sign_in` block, the one the earlier job-search and Instagram applications
    share: the paths of the sign-in page, each starting with `/`, and
    for each field a credential id and a selector of 1 to 200 characters. The block is compiled into the shell with
    the pack (SP-B D-1) and held by the crate `packs`. A selector is data for `querySelector` and is never
    evaluated as text.
*   **R-30. When a form is filled.** On the `Finished` event of a tab's load, and only when every condition holds,
    checked in this order; the first that fails is the reason, kept as a code:
    1.  the setting `autofill` is on. It is off until the person turns it on, on Home (PROPOSED, D-5);
    2.  the gate is `ACTIVE`;
    3.  the window is shown and not minimised, and the tab is the active one;
    4.  the load is marked person-started. The mark is positive: the shell sets it for a tab inside the commands
        that carry the person's own act (an address typed in the bar, a bookmark pressed, an application's tab
        opened by the person), and the next `Started` event of that tab takes it. **A load with no mark is not
        filled.** A load a page started (a redirect, a script, a link pressed inside the page) has no mark, because
        the shell cannot tell a person's press inside a page from the page's own navigation; such a load is not
        filled, and the person types the sign-in. A tool that navigates never sets the mark;
    5.  the site's pack has a `sign_in` block;
    6.  the tab's address is `https`, its host is the pack's exact host with no userinfo and no port (SP-B R-4a), and
        its path begins with one of the block's paths. A sign-in provider's page (a Google or Microsoft page reached
        from the site) is never filled with the site's entry;
    7.  no fill ran yet in this load;
    8.  the vault is `Ready` (`vault.rs:42-51`) and the site's entry holds every field the block declares;
    9.  the person pressed the fill's card for this site and this load (R-35).

    Conditions 1 to 7 are judged before the vault is opened, and a page that is not a sign-in page begins no step and
    shows nothing (the order of the earlier job-search application's sign-in module).
*   **R-31. The tab is reserved.** The shell reserves the tab the way a script run does (`pack_host.rs`, `reserve`)
    before it reads the address, so a navigation that starts between the check and the evaluation ends the fill:
    the `Started` event (`tabs.rs:229-238`) drops the reservation and the text is not sent.
*   **R-32. The fill text is the shell's.** One fixed text, written in the shell, into which the site's origin, the
    field ids, the selectors and the values enter only as JSON string literals with `<`, `>`, `&`, U+2028 and U+2029
    escaped (`sign_in.rs:147-163`). Its first statement compares `window.top` with `window` and
    `window.location.origin` with the origin literal, with `===` and with no call, and returns before anything else
    when either differs. It then finds every element, and only when every one is an input element sets each value
    and dispatches `input` and `change`. It presses nothing, focuses no submit control and submits no form. It
    answers the list of field ids it filled, never a value. The text and the values are wiped from memory when
    dropped.
*   **R-33. What the fill text cannot promise.** After the origin check the text calls functions the page controls
    (`querySelector`, the value setter, `dispatchEvent`). A page on the site's own origin that replaced them receives
    the values, as it would when the person types them. The check that matters is the origin's, and it calls
    nothing. That `window.location` and `window.top` cannot be redefined by a page in WebView2 is assumed from the
    HTML standard and is not proven here (it is open in SP-B too).
*   **R-34. A visible step.** A fill is a recorded host step, begun before the vault is opened, whose line names the
    site, "sign-in form" and the field ids. A fill whose step cannot be recorded does not start.
*   **R-35. A fill is behind a card (PROPOSED, D-6).** `spec/10` R-10.59 says that "using a stored secret afterwards
    (signing in, sending) is an operation of the host with its own impact and its own card". Filling with no submit
    is neither of those two words, and the text has no rule for it; the conservative build is a card (LIB-62 S-5).
    So when conditions 1 to 8 of R-30 hold, the shell shows one card in the panel that names the site and the field
    ids, never a value, and fills only after the person's press on it, for that site and that load. Its impact
    (a press, or the PIN) is decided with the cut; the proposal is a press, because a fill keeps no data and sends
    nothing (R-19.2).

### Placement and dependency rules

*   **R-36. Crates.**

    | Thing | Where | May depend on |
    |---|---|---|
    | the gate's holder and copy, the gate file, the credential store over the verifier store, action rows, snapshots, security events, `propose`, the card commands | `src-tauri/src/gate/` (new) | `lumi`, `rusqlite`, `argon2`, `zeroize`, `broker`, the store crates, the vault's `CredentialManager` store type |
    | the write tool's declaration, its two requests, their shapes | `contracts/<domain>` | `serde` only, as today |
    | prepare (shape) and execute (forward), implemented | `domains/<domain>` | its contract |
    | the write operation with its digest precondition, `saved_row`, `digest` | `stores/<domain>` | its contract, `rusqlite`, `sha2` |
    | cleared writes, `withdraw`, `audit_of`, `copy_once` | `crates/broker` | nothing new |
    | the `sign_in` block | `crates/packs` | nothing new |
    | the fill decision (pure) and the fill text | `crates/packs` or a new `crates/signin` (D-7) | no `tauri`, no `vault` |
    | the fill's host side, the secret form's commands | `src-tauri/src/` | `vault`, `packs`, `tabs` |

    The store crate is linked by the shell alone (`stores/jobs/src/lib.rs:4`), so the shell reading a row
    through it moves no statement of a domain into the shell.
*   **R-37. New architecture rules** in `crates/ipc/tests/architecture.rs`: no crate under `domains/`, `contracts/`
    or `stores/` names `lumi::gate`, the vault, the gate file or the verifier store; `card_decide` and
    `card_decline` check the label `lumi` and no other, and `gate_enroll`, `gate_unlock` and `gate_recover` the
    label `main` and no other; no contract lists `secret` (R-28); every `WRITE_TOOLS` entry names a prepare
    request, an execute request and a stored operation marked `write: true`; no file outside `src-tauri/src/gate/`
    opens the gate file or names the verifier's target.
*   **R-38. IPC.** No new envelope kind. Prepare and execute are ordinary requests of protocol v1. A runtime's
    refusal detail is never forwarded to the model (SP-B R-27b); the shell writes the `gate.*` and `host.*` codes
    itself.

### What each record holds

| Kept | Where | Holds | Never holds |
|---|---|---|---|
| The verifier | the verifier store (R-6a) | Argon2id's encoded text: parameters, salt, result | the PIN |
| The proposing step, the decision's steps | `history.sqlite`, as today | the tool, the action id, counts, a status, a code | a line's text, a title, a link, the PIN |
| The action row | the gate file, `action` | the tuple, the change lines (the titles and links of the person's own records), status, impact, proposer, times, form, snapshot id, `verified`, code | the PIN; a saved value |
| The snapshot | the gate file, `snapshot` | the whole record before the change, up to 256 KiB | a saved value |
| Security events | the gate file, `security_event` | the columns of R-22 | the PIN, its length, a hash of it (R-19.54), a code's detail |
| The gate record | the gate file, `gate` | state, marker, failure count, last failure, epoch | the verifier; anything about the PIN |
| The broker's audit | the domain's file, `broker_audit` (today) | time, domain, correlation id (`ac-7`), operation, kind, rows | parameters, a result |
| The whole-file copy | `<app data>\data\<file>.before-first-change` | the domain's store as it was before the first change | — |
| A fill's step (P5c-4) | the step | the site, the field ids, the outcome or the reason's code | a value, a selector's match |
| A secret form's step (P5c-3) | the step | the resource id, the field ids, the outcome, the time | a value, a length, a prefix, a hash |
| Standard error | the process's log | the same codes | the same exclusions |

`/cards` shows a row's lines to the person. A line holds a posting's title and link, so a capture of `/cards` or of
a card is private, as a capture of the postings is.

## Critical User Journeys

### CUJ 1: A change by hand, confirmed

*   **Given**: the gate `ACTIVE`, a saved posting in `jobs`'s store.
*   **When**: the person types `/postings`, reads the `row` of one posting, types
    `/tools call saved_posting_forget {"row": 41}`, reads on card `ac-7` the title, the company and the link the
    shell read for row 41, types the PIN in the card's field and presses "Forget posting".
*   **Then**: the card shows `applied` and the path of the whole-file copy; the posting is gone from `/postings`;
    `/cards ac-7` shows the row, its line, the snapshot's id and "confirmed with the PIN"; `/history` shows the two
    episodes with the action's id.

### CUJ 2: Declined, and a wrong PIN

*   **Given**: a card `proposed`.
*   **When**: the person presses "Decline"; or types a wrong PIN and presses "Forget posting".
*   **Then**: declined ends `cancelled` and nothing changed; a wrong PIN leaves the card `proposed`, shows "not
    confirmed" as text, counts one failed try (`/gate` shows the count), and the posting is still listed.

### CUJ 3: Changes locked

*   **Given**: the gate `ACTIVE`.
*   **When**: the person types `/lock`, then calls the write tool by hand.
*   **Then**: Home and the panel's header say "Changes locked"; the call answers `gate.locked` and no card appears;
    `/postings` and every read tool still answer and every tab is as it was; unlocking with the PIN on Home makes
    the write tool propose again.

### CUJ 4: A saved sign-in fills and is not submitted (P5c-4)

*   **Given**: `autofill` on, an entry for the site stored through the form, the site signed out.
*   **When**: the person opens the site's tab from Home, its sign-in page loads, and the person presses the fill's
    card.
*   **Then**: the fields hold the values, the page's button is not pressed, and a step names the site and the field
    ids. A sign-in page reached by a tool's navigation, or by a redirect the page started, shows no card and is not
    filled.

### CUJ 5: The PIN was forgotten

*   **Given**: the gate `ACTIVE` or `LOCKED`, and a person who no longer knows the PIN.
*   **When**: the person deletes the entry `InovaCC.Casement.Gate.Verifier` in Windows' Credential Manager, starts
    Casement, and sets a new PIN on Home.
*   **Then**: Home said "The PIN was removed: changes are off" before the new PIN and "Changes on" after it; every
    card that waited is `refused` with `gate.recovery_required`; the postings, the history and the snapshots are as
    they were; `/gate` shows the recovery among the security events.

## The first cut and the cuts after it

| Cut | What | Seen how | Needs |
|---|---|---|---|
| **P5c-1** | the rule list below | tests on a seeded scratch folder and a verifier store in memory; then CUJ 1, 2, 3 and 5 in the running application by the operator's own hands; no paid turn | D-1, D-4 |
| **P5c-2** | The same tool offered in a turn: the gate's copy in place of `engine.rs:286`, write entries only in `ACTIVE`, the proposal answer to the model (`card.rs:227`), the untrusted-content notice on the card (`CardWords::notice`, `card.rs:217`), the library's `Desk` over the host's records; rotation and removal (R-8.2); the person's path for a lost PIN with the operating system's prompt behind a `Prompt` trait (R-19.50); the tray's "Lock" entry and waiting text (R-23); the setup card when no model key is stored (ST-05, `platform-architecture.md:355`); the first low-impact press | one paid turn: "forget the posting from X" raises the card | a paid turn's authorization |
| **P5c-3** | The secret form (R-24 to R-28), "Saved sign-ins" on Home | the operator stores an entry; `/history` shows field ids only | the operator's own hands |
| **P5c-4** | Sign-in fill (R-29 to R-35), with one site's `sign_in` block, the positive person-started mark of R-30.4 and the fill's card | CUJ 4, the operator's own hands on a signed-out site | D-5, D-6 |

**P5c-1, as a rule list.** In: R-1 to R-5; R-6, R-6a, R-7, R-7a, R-8.1, R-8.3, R-8a; R-9, R-10; R-11, R-11a,
R-11b, R-12 to R-22c for one high-impact tool called by hand; R-36 to R-41. Not in, each named where it goes:

| Left out of P5c-1 | Goes to |
|---|---|
| a write tool in a turn (R-11a) | P5c-2 |
| rotation and removal of the PIN (R-8.2); the person's own path for a lost PIN, with the operating system's prompt | P5c-2 |
| a low-impact card's press (R-13) | with the first low-impact tool |
| the tray's entry and waiting text (R-9, R-23); `shell.rs` is not touched | P5c-2 |
| the library's `Desk` (R-3) | P5c-2 |
| restoring a snapshot | a later slice |
| a write tool whose state the shell cannot read | a later cut, not designed |
| R-24 to R-35 | P5c-3, P5c-4 |

P5c-1 in five lines:

1.  The shell runs the library's gate over the gate file; the person sets a PIN on Home, and its Argon2id verifier
    rests in one Credential Manager entry.
2.  `jobs` declares one write tool, `saved_posting_forget`, and its listing shows each posting's `row`.
3.  `/tools call` of it makes the shell read the row and show a card built from that read; nothing changes.
4.  The person types the PIN on the card; on acceptance the shell reads again, snapshots, clears one write at the
    broker and sends execute once; the store deletes only the row whose digest matches.
5.  The shell takes the id back under the lock a write runs under, then looks for itself; `/cards`, `/history` and
    `/gate` show what happened.

## Changes (P5c-1)

No code is in this document. Each file, and why:

| File | Change | Why |
|---|---|---|
| `src-tauri/src/gate/mod.rs` (new) | the gate's holder and its copy in Tauri state; `gate_status` (`/gate`), `gate_lock` (`/lock`), `gate_unlock`, `gate_enroll`, `gate_recover`; the one-at-a-time flag; the start sequence | R-1 to R-10 |
| `src-tauri/src/gate/file.rs` (new) | the gate file: the DDL of R-22, the `GateStore`, action rows, snapshots, security events, pruning | R-4, R-22 |
| `src-tauri/src/gate/verifier.rs` (new) | the trait `Verifiers` (read, write, remove), its Credential Manager implementation over the vault's store type, a store in memory for tests; the `CredentialStore`: the format, Argon2id with the declared parameters, the constant-time comparison, wiping | R-6, R-6a |
| `src-tauri/src/gate/cards.rs` (new) | `propose`, `card_decide`, `card_decline`, `cards_list` (`/cards`), steps 11 to 16, the start sweep | R-11 to R-22b |
| `src-tauri/Cargo.toml` | `argon2` 0.6.0 as a direct dependency (it is in `Cargo.lock` already); `zeroize` if not direct yet. The `windows` features do not change | R-6 |
| `src-tauri/src/tools.rs` | `call_by_hand` sends a write tool to `propose`; `route` is unchanged | R-22b |
| `src-tauri/src/registry.rs` | `write_tools()`, `write_tool(name)`, the shell's impact table | R-14, R-40 |
| `src-tauri/src/lib.rs` | the new commands and the gate's state; each command checks its webview's label | R-7, R-12 |
| where a turn is started (`src-tauri/src/engine.rs` or the command in `lib.rs` that calls it: the builder's first reading) | the start is refused `gate.recovery_required` in the two recovery states; the constant at `engine.rs:286` stays | R-5, R-11a |
| `crates/broker/src/lib.rs` | `clear`, `withdraw`, `audit_of`, `copy_once`; the write checks of `ask` under the files' lock; `release` takes the files' lock first | R-17a, R-18, R-20 |
| `src-tauri/src/stores.rs` | the store crate's two new refusals mapped to `not_found` and `conflict` | R-18a |
| `contracts/jobs/src/lib.rs` | `row` in `SavedPosting`; `WriteDeclaration`, `WRITE_TOOLS`; the names and shapes above; the second stored operation | R-39 to R-41 |
| `domains/jobs/src/lib.rs` | prepare (shape) and execute (forward) | R-11, R-19 |
| `stores/jobs/src/lib.rs` | `row` returned by the page; `saved_row`, `digest`; `saved_postings.forget` with its precondition | R-11, R-11b, R-18a |
| `src-tauri/src/bring_postings.rs` | the import sets `row: 0` | R-39 |
| `crates/ipc/tests/architecture.rs` | the rules of R-37 | R-37 |
| `src/lumi.tsx`, `src/cards.ts` (new), `src/cards.test.ts` (new) | the card: title with the verb and `ac-<n>`, proposer, lines as text, the PIN field and its label, the button, the state as text, the final state; `/cards`, `/gate`, `/lock` | R-12, R-12a, R-13 |
| `src/postings.ts`, `src/tools.ts` | each posting's `row` | R-39 |
| `src/history.ts` | the action's id on a step that has one | R-22a |
| `src/home.ts` | "Set a PIN" with its two fields and its paragraph, the gate's line ("Changes on", "Changes locked", the "changes are off" lines), "Lock changes", the unlock field, "Set a new PIN" in recovery, the words of the forgotten-PIN path | R-5, R-8, R-9, R-10 |
| `docs/BACKLOG.md`, `docs/lumi/conformance/<date>-casement-gate-and-cards.md` (new) | the slice's row, and the as-built reading: the verifier's declared parameters, and the distances of this cut (no rotation, no removal, no person's recovery path: R-19.113; D-13 against R-19.29; R-19.68's second preparation; R-19.109's event if it is not emitted yet) | R-6, R-8 |

Not changed in P5c-1: `src-tauri/src/shell.rs`, `src-tauri/src/history.rs` (its tables and its sentence stay),
`src-tauri/capabilities/default.json` (it already lists `main` and `lumi`, and it does not gate these commands).

## Acceptance cases

**Proven first on a seeded scratch folder, with no real data and no real verifier store.** The broker is made with
`broker_in(folder)` (`src-tauri/src/stores.rs:43`) over a test's own folder (`TestFolder`, `stores.rs:78`), seeded
through the store crate; the verifier store is the one in memory; the PIN is a value the test makes up; the runtime
is a played one where a case says so. No test of this cut touches the Credential Manager. The running application
cannot be pointed at a scratch data folder today: its folders come from the application's identity (`stores.rs:49`,
`src-tauri/src/identity.rs:80`) and no setting overrides them. Adding one would touch the identity rules, so it is
not proposed: the scratch folder is for tests only.

| Id | Case | How |
|---|---|---|
| A-1 | Before enrollment a write call answers `gate.not_enrolled`, and `/tools` shows the tool | a test; then by hand |
| A-2 | The whole path on a seeded folder: enroll, propose, confirm with the PIN, the row is gone, the action row is `applied` and `verified`, the snapshot holds the whole row with `source`, `source_id` and `profile`, one audit row carries `ac-<n>` | a test |
| A-3 | The posting changed between proposal and confirm: `gate.action_stale`, the row `refused`, nothing deleted | a test |
| A-4 | The posting changed between step 11 and the write: the store answers `conflict`, nothing deleted, the row `failed` | a test on the store operation; falsified by removing the comparison |
| A-5 | A played runtime sends, under the cleared id, another row or another operation: `conflict`, `unauthorized`; a second write under the id: `unauthorized`; a write under an id that was never cleared: `unauthorized` | a test on the broker; falsified by removing each check |
| A-6 | A played runtime that answers after the deadline: its late write is `unrecorded`, the row is `failed` with `verified = false`, the posting is still there | a test |
| A-6a | The same, with the write parked between its admission and its transaction: a test hook holds the files' lock while the runtime's ask waits for it; the shell's `withdraw` then returns `true` and the parked write answers `unauthorized` and deletes nothing. Falsified by moving the checks back outside the lock: the write then lands after the row was called `failed` | a test on the broker |
| A-7 | A played runtime that answers ok and wrote nothing: the row is `failed`, not `applied` | a test |
| A-8 | The same card confirmed twice: the second answers `gate.action_not_pending` (R-19.80). Decline on a row that is `applying`: `gate.action_not_pending`, the row unchanged | a test |
| A-9 | A lock before the decision is taken: `gate.locked`, the row `proposed`, no verification event, the failure count unchanged. With the epoch advanced by a test hook between check 9 and check 11: `gate.decision_void`, the row `refused` | a test |
| A-10 | A row `applying` at start becomes `failed`, `host.interrupted`, keeps its snapshot, and no execute is sent | a test |
| A-11 | The PIN: `12345` and `12a456` are refused by the format and nothing is stored; two fields that differ store nothing; five wrong PINs give a delay of 30 s shown as text, during which a right PIN answers `gate.throttled` and is not counted; a right PIN after the delay resets the count; a restart inside the delay keeps it | a test |
| A-12 | A second value-taking command while one runs: `host.decision_open`; the window hidden: `host.window_hidden`, the PIN not verified | a test |
| A-13 | No step, event, audit row, gate-file row or line of standard error holds the test's PIN, its length or a digest of it; no row of `history.sqlite` holds a title or a link | a test that searches every recorded row |
| A-14 | The store crate's digest equals the library's `before_digest` on a seeded row | a test |
| A-15 | `card_decide` called from a webview labelled `main`, and `gate_unlock` from `lumi`, are refused | a test on the label checks |
| A-16 | Start with a verifier and no marker (an enrollment cut short): the verifier is removed and enrollment then succeeds. Falsified by removing the repair: `open_enrollment` refuses | a test |
| A-17 | Start with a verifier store that fails to read: `host.verifier_unreadable` on every act, the gate row unchanged, and the next start with a store that reads is `ACTIVE` again | a test |
| A-18 | Start with a marker and no verifier: `RECOVERY_REQUIRED`; a turn's start is refused; `gate_recover` refuses every `proposed` row, enrolls the new PIN and ends `ACTIVE`; the old PIN is then wrong | a test |
| A-19 | The whole-file copy: a leftover temporary file is replaced; a copy that fails the check refuses `snapshot.failed` with the row `proposed`; a second decision makes no second copy. A snapshot insert that fails leaves the row `proposed` | a test |
| A-19a | A gate row that cannot be read: the surface's words, and the first presentation answers `gate.throttled` and starts 30 s | a test |

**In the running application, by the operator's own hands (after D-1 and D-4).** Typing the PIN is his act: no
automated run, no agent and no desktop automation types it, and no capture shows the field while it holds a value.

| Id | Case |
|---|---|
| A-20 | Enrollment on Home; `/gate` says `ACTIVE`; a restart still says `ACTIVE` |
| A-21 | CUJ 2: a card declined; a card with a wrong PIN |
| A-22 | CUJ 3 |
| A-23 | CUJ 1, on a posting the operator chooses, after his word; the whole-file copy exists at the path shown |
| A-24 | CUJ 5, if the operator wants to see it: it deletes the Credential Manager entry, which is his act |

**Needs a paid turn (P5c-2):** the model's write call raises the same card; the model is told nothing changed; a
turn after a page read shows the untrusted-content notice on the card.

**Needs the operator's own hands and a real site (P5c-3, P5c-4):** an entry stored through the form; CUJ 4; a
sign-in provider's page left empty; a fill refused with the window minimised.

Every test above is the author's and proves nothing about intent. What is seen in the running application is
reported as "observed on your machine", and only the operator says whether the slice is done.

## Alternatives Considered

*   **The Windows consent prompt as the gate credential** (drafts 1 and 2; the earlier job-search application). Not built: it DEVIATES from R-19.45 (a typed value and an
    Argon2id verifier), the operating system's prompt appears in `19` only as the second factor of declaring the
    credential lost and of recovery, and the library has no form for it (LIB-62). It stores nothing new, which is
    its merit. It is the operator's decision (D-1), not a reading of the text; what a dismissed prompt counts as,
    what a rotation is and whether enrollment is one prompt are undecided with it (S-1, S-2, S-3, S-6).
*   **The verifier in a file of the shell's own** (`gate\verifier`), outside the gate file. Not proposed: the
    administrator's path of the text is "removing the verifier from the protected store" and names the OS user's
    credential store. It would need no new Credential Manager entry; it stays as the second choice of D-1.
*   **The library's `Desk` for steps 9 to 12 in P5c-1.** Rejected by author for this cut: it needs the library's
    records, catalogue, registry and host data together (`tools/src/decide.rs:307-325`). It returns in P5c-2.
*   **The runtime prepares the card (draft 1).** Rejected after the review: the lines, the digest, the snapshot and
    the outcome were then the runtime's word, so the person would confirm what a wrong runtime said. The shell
    reads.
*   **The shell performs the write itself through the broker** (`Broker::shell_write`,
    `crates/broker/src/lib.rs:217`). Rejected by author for this cut: the write would leave the path every later
    tool's write takes (`docs/adr/0005-lumi-in-the-shell-tools-in-the-runtime.md`). It is the simpler design for a
    record the shell can read, and it remains the fallback if a cleared write proves not enough.
*   **Keying the tool on `link`.** Rejected by the code: it may be absent and is not unique (R-39).
*   **A lock during a decision voids it and refuses the row** (draft 2, as the library's `Desk` does,
    `decide.rs:581-583`). Replaced: with the mutex held from the state's check to `applying` there is no such
    moment, and a card that was only waiting stays `proposed` as R-19.20 says.
*   **One request that decides and writes in the runtime.** Rejected by author: a card is decided only in the shell
    (`platform-architecture.md:271`).
*   **The gate follows the vault's state** (the earlier job-search application). Rejected by author: a
    vault that does not open would lock every domain's writes, and only the person locks (R-19.21).
*   **A typed confirm in the chat ("yes"), or the PIN in the message box.** Rejected by `spec/19` R-19.40 and
    R-19.110.
*   **The action rows in `history.sqlite`** (draft 1). Rejected after the review: the history says it never stores a
    title (`history.rs:15`), and a card's lines are titles.
*   **The fill as a pack script.** Rejected by author: a pack never holds a value
    (the earlier umbrella design).
*   **Fill on by default** (the earlier job-search application), **and a fill with no card** (draft 2). Rejected: off by
    default, and behind a card (LIB-62 S-5).
*   **A load with no mark is the person's** (draft 1, R-30.4). Rejected after the review: it fills by default.

## Open decisions

Each is the operator's. The proposed value is the one this draft is written on. "Undo" says how to go back.

| Id | Decision | Proposed | What it affects, and how to undo |
|---|---|---|---|
| D-1 | The gate credential, and where its verifier rests | a PIN of 6 to 12 digits typed in the shell's own field, Argon2id verifier (the specification's own text); the verifier in a **new** Credential Manager entry `InovaCC.Casement.Gate.Verifier`. Alternatives: the verifier in a file of the shell's own; the Windows consent prompt as the credential (a deviation from R-19.45). **Needs the operator's word: a build writes a new Credential Manager entry only at his own enrollment** | one more secret for the person to remember. Undo: delete that entry by hand (it is also the forgotten-PIN path); nothing else depends on it |
| D-3 | Where the card is drawn and decided | the `lumi` panel only; enrollment, unlock and recovery on Home only | none |
| D-4 | The first write tool | `saved_posting_forget`: it deletes one saved posting. Proven first on a scratch folder; one whole-file copy before the first real execute; the real deletion is the operator's own act on a posting he chooses. **Needs the operator's word** | one row of `jobs.sqlite`. Undo: no restore surface; the row is whole in the snapshot and in the copy, and the posting can be saved again from its link. A write that adds a column (`note`) instead is a migration of the real store |
| D-5 | `autofill` at first start | off | a default |
| D-6 | A fill is behind a card | yes, a press per site and load (R-35) | one press more per sign-in; a setting later |
| D-7 | Where the fill's pure part lives | `crates/packs` | a move between crates |
| D-9 | Snapshot bound | 256 KiB per record | a constant |
| D-10 | Removing a saved sign-in asks the PIN | yes (R-27) | a press instead |
| D-11 | How long security events are kept | not pruned in P5c | a number |
| D-12 | Where cards and snapshots are kept | a file of their own, the gate file (R-22) | a move of four tables |
| D-13 | A verifier that cannot be read at start | changes are off for that run and nothing is persisted (R-4a.3), where R-19.29 reads `RECOVERY_REQUIRED` | following the text instead means one failed read forces the forgotten-PIN path |
| D-14 | A write whose answer was lost and whose effect the shell observed | the row `failed` with `verified: true` (R-20 row 5); the text does not decide | one word on the card and in the row |
| D-15 | The lock hides nothing | yes: "Changes locked" stops changes only (R-10) | hiding `/history` and card lines while locked is a later change of the panel |

D-2 and D-8 of draft 2 (how the prompt meets the library; a dismissed prompt) no longer apply to what is built.

### What a build may do before the operator's word

**Before D-1 is answered, a build may:**

*   write all of P5c-1 behind the `Verifiers` trait and run every test on the store in memory;
*   add `argon2` as a direct dependency;
*   run the application and observe what needs no enrollment: Home's "changes are off" line, `/gate`, `/tools`,
    `/postings` with `row`, and a write call refused `gate.not_enrolled` (A-1). At such a start the shell only
    reads the verifier's target (it finds nothing) and writes nothing to the Credential Manager.

**It may not, before D-1 and ever unattended:**

*   enroll, unlock, recover or decide a card in the running application. Each needs the PIN typed by the operator;
    enrollment writes the new Credential Manager entry. No automated run, no agent and no desktop automation types
    a PIN or presses "Set a PIN"; an observation stops in front of the field;
*   run a test against the real Credential Manager for the gate, with a throwaway target or otherwise (the vault
    has one such ignored test, `vault.rs:1189-1195`; the gate gets none before his word);
*   give the vault a Windows Hello signer, create the key `InovaCC.Casement.Vault` (`labels.rs:15`), touch the
    vault's own entry, or change how the vault's master rests. P5c does none of these.

**Before D-4 is answered, a build may:**

*   write the tool, the store operation and the broker's checks, and run them on test folders;
*   after the operator enrolled: propose a card on the real store and decline it (A-21, A-22). Neither writes
    `jobs.sqlite`; they write the gate file and the history. A decision with a wrong PIN makes the whole-file
    copy (R-13 check 6 comes before the PIN) and writes nothing else.

**It may not, before D-4:**

*   confirm a card on the operator's real store. The first real deletion is the operator's own act, on a posting he
    chooses, after his word;
*   add a migration to `jobs.sqlite`. P5c-1 adds none: `row` is a column that exists.

**In every cut:** storing or filling a real sign-in in an observation is the operator's own hands.

## What the donors do that is not carried over

| Donor | Does | Here |
|---|---|---|
| Earlier job-search application | confirms with the Windows prompt | a typed PIN, as the specification states |
| Earlier job-search application | derives the gate's state from the vault and the verifier | the gate has its own record; the vault does not lock it |
| Earlier job-search application | fills by default, and fills the provider's sign-in window from the provider's own entry, opening the form when there is none | off by default, behind a card; the provider's window is not filled in P5c |
| Earlier job-search application | uses a `login_wall` reader gate in place of a path | the declared paths only |
| Earlier Instagram application | fixes the gate to active | a real gate |
| Earlier Instagram application | unsaves on Instagram after keeping (the earlier umbrella design) | a send: not in P5c |
| Earlier browser application | no card and no prompt for a fill or a sign-in; `site_login` presses and submits; a sign-in captured on submit and saved with no prompt (the departure note of 2026-11-19) | none of it; the person signs in |
| Earlier browser application | the Windows prompt to show one stored value back in `/vault` | no value is shown back in P5c |
| Earlier browser application | a vault sealed with Windows Hello converted to the session envelope | not touched |

## Questions for the specs session

S-1 to S-10 were sent and answered (LIB-62); the answers are in `review-2.md` and applied above. S-1, S-2, S-3 and
S-6 are undecided there with the main question (a system prompt as the credential), which is the operator's. New,
not sent yet:

| Id | Question |
|---|---|
| S-11 | "The credential store", "the protected store" and "the OS user's own credential store" (`19` section 3.1, 4.2): must the verifier rest in the operating system's credential store, or is any store of the host outside the record that holds the marker and the count enough? |
| S-12 | R-19.29 sends an unreadable verifier with a marker to `RECOVERY_REQUIRED`. Is a host that, on a read that fails, refuses every act of the gate for that run and persists nothing, within the text or a distance? |
| S-13 | R-19.117's format is digits only, 6 to 12. May a host ask the value twice at enrollment (a guard against a mistyped PIN), given G3's "one submitted value"? |

## Not verified

*   **The Credential Manager store type.** `EnvelopeStore` was read for `target`, `read` and the replacing write
    (`src-tauri/src/vault/store.rs:15-27`); whether it has a removal, and its size bound against an Argon2id
    encoded text, were not read. The gate's `Verifiers` trait may need its own three calls over the Win32
    functions the crate already enables (`Win32_Security_Credentials`, `src-tauri/Cargo.toml:68`).
*   **Argon2id's cost on this machine** at t = 3, p = 4, m = 64 MiB: not measured. It is spent inside the gate's
    mutex (R-13), once per presentation.
*   **Where a turn is started**, for the one refusal of R-11a: the function was not read for this draft.
*   Whether the library's `Desk` can be used whole in P5c-2: reading `tools/src/dispatch.rs:621-766` and
    `records/src/store.rs` is the first task of P5c-2.
*   That the files' lock of the broker gives the ordering R-18 and R-20 state under every failure; A-6 and A-6a
    test the deadline and the parked write only.
*   R-19.109 (`authorization.changed` on every gate transition) and R-19.141 (the declared gate): not designed
    here; the as-built reading says what the cut does.
*   That `window.location` and `window.top` cannot be redefined by a page in WebView2 (R-33).
*   What the vault holds, and what the Credential Manager holds: neither was read, by the rule of this work. The
    code says a vault this application made has no Windows Hello signer (`vault.rs:203-210`,
    `stored-identity.md:157-158`).
*   The specification's sections 4.9 and 4.10 of `19`, section 3 of `10`, and files `22` and `23` were read only
    where cited; R-02.44 and R-19.14 are quoted from the specs session's answer.

## What this document contradicts

*   The earlier umbrella design, ST-33: "the system's credential prompt, raised by the window on the server's
    request". Here the credential is a typed PIN, and the shell verifies it.
*   The earlier umbrella design, ST-31: the "secret message class" is not built in P5c, because no message
    carries a secret (R-28).
*   `platform-architecture.md:214-216` lists `secret` among what a domain may ask; P5c forbids listing it until a
    slice needs it.
*   `platform-architecture.md:254` puts the action rows with the history; here they are in a file of their own
    beside it (R-22), for the reason given there.
*   `spec/19` R-19.29: an unreadable verifier is not sent to `RECOVERY_REQUIRED` (D-13).
*   `spec/19` R-19.113: rotation, removal and the person's recovery path have no place in P5c-1.
*   `spec/19` R-19.68 ("prepare again"): in P5c-1 the second preparation is the shell's own read of the record, not
    a second request to the tool (R-16).
*   `docs/adr/0005-lumi-in-the-shell-tools-in-the-runtime.md`: for this one tool the shell reads the record a tool
    of the runtime will change. The write still goes through the runtime.
