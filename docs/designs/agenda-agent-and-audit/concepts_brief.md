# The agenda agent and the audit history

* **Author:** the operator
* **Date:** 2026-11-21

## Overview

Casement gets two things, in this order.

1. **An audit history.** Every action of Lumi, of each agent of Lumi's team and of the host itself is recorded on disk
   before it starts: who did it, what was done, on what kind of thing, when it began, when it ended and how it ended.
   The person sees it in the panel while it happens ("Altair, the agenda agent, is reading the calendar") and reads it
   later in a History screen. Nothing turns it off.
2. **The agenda agent.** The first named agent of Lumi's team in Casement. It reads the person's Google calendar, mail
   and Drive files, and proposes calendar events as cards the person confirms. Lumi tells the person which agent it
   calls, and every step the agent makes is in the history under the agent's name.

The operator asked for both on 2026-11-21, in these words (Spanish, spoken; "UMI" is Lumi):

> "que generaras un agente, o si ya existe un agente para tomar cuenta de calendarios, agenda y todo eso. […] el
> agente fulano está leyendo el calendario, está colocando una tarea en el calendario. El agente fulano está leyendo
> el disco, Google Drive. […] Que todo quede evidente. Y en el histórico. […] una regla difícil de quebrar, que en la
> especificación del UMI esté que toda acción tiene que tener auditoría. Para saber que alguien hizo algo, que algún
> agente hizo algo, en qué periodo de tiempo, necesito que todo quede documentado. […] agente fulano recibió un
> mensaje, un evento o dos eventos. Ahí haciendo búsqueda en la base de conocimiento, calculando, ejecutando, todo
> tiene que quedar evidente."

## Analysis

### What the Lumi specification already binds (read at specs commit 096430d)

* L30, "Nothing happens silently" (`spec/00-overview.md:143`): no operation done by Lumi or by the host for Lumi is
  hidden; each is shown, or recorded for listing where the host has no screen, and nothing turns that off.
* R-22.56 (`spec/22-presence.md:374`): every operation the host does for Lumi outside a tool call is a step of an
  episode; with no turn open the host opens an episode of kind `maintenance`.
* R-22.57 (`spec/22-presence.md:384`): a step says what is done (its label), on what (a detail line in the host's fixed
  words, on the person's own surface only) and how it ended (status and code).
* R-22.58 (`spec/22-presence.md:389`): no setting turns recording or showing off; an operation whose step cannot be
  recorded is not started (`presence.step_unrecorded`).
* R-22.53 to R-22.55 (`spec/22-presence.md:330-354`): a read of the person's own data (mail, a calendar, files)
  happens only inside a step and draws a reading list; the record keeps the list's counts and nothing else.
* R-22.5 and L10: a step carries a label, a kind, a status, a size and a code; never an argument, a result or text.
* L2: the model changes nothing; a write tool only proposes a card that a person confirms.
* `spec/26` section 24.1, still PROPOSED (`spec/26-capabilities-proposed.md:400-424`): Lumi orchestrates and tells the
  person which agent it calls; agents speak only to Lumi; every agent is shown with its role, name and alias, "and
  each call and result is shown by identity"; the alias is one star name, unique in the installation.

### What the specification does not say yet

The operator's words were relayed to the specification's own session, which recorded them as **H-187** (branch
`feat/harness-learning` of `inovacc-shared/specs`, commit 4ca74ce) with four questions for him and no rule drafted.
The four points, each a distance waiting on his decision there, not a rule of this document:

1. Audit as a rule of its own: the record is kept in the history in every host, shown **and** kept.
2. The step names the acting agent. The step of `22` section 6.1 has no member for it.
3. The step has a period. Section 6.1 has `at` and `recorded_at`, and no end time.
4. Intake is a step: "received a message, one event or two events".

Casement records the agent, the end time and the intake in its own history from the first slice. These are members the
host adds to its own record; none of them is put into a step sent to a peer or a headless listing until the
specification decides.

### Where Casement stands today

* The step recorder records nothing. `src-tauri/src/engine.rs:170-176`: `begin` raises a counter and `end` is empty.
  The library says of exactly this (`shared/specs/lumi/core/rust/host/src/presence.rs:12-13`): "A recorder that
  records nothing would be a silent mode (R-22.58), so none is offered." It came with the example the base was copied
  from. This is the defect the first slice closes.
* Records live in memory. `engine.rs:211` starts the engine over `MemoryStore::new()`; a conversation and its audit
  rows end with the process (story ST-06 of the unification design is not done).
* The team is test equipment. `src-tauri/src/team.rs` holds three made-up agents with a keyword router; story ST-02
  removes it. The library's team module (`lumi::team`: `Identity`, `Registry`, `Descriptor`, `AliasPool`, `Budgets`,
  `Orchestrator`, `Event`) stays available behind the feature `q-14-8`, which `src-tauri/Cargo.toml` already turns on.

### What the donors already have

* **The earlier job-search application's activity journal** ("Registro"): a journal module (992 lines), a host module (388) and
  a screen (246). One JSON line per event, appended as it happens, one file per local
  day, kept 30 days. A line is `{t, seq, kind, actor, tab?, …}` with `actor` one of `person`, `lumi`, `page`, `host`.
  It mirrors the recorder's steps. It stays on the computer and no Lumi tool reads it. Its inventory row calls it
  built and observed.
* **The earlier job-search application's durable records**: a store module (655 lines), the library's `records::Store` over SQLite,
  one transaction per batch; and an episodes module (358), the host's `maintenance` episodes and their
  steps in the same file, a reading list kept as counts only.
* **The Google connector**: the Google crate in the earlier job-search application (16 files; OAuth with PKCE over a loopback address; scopes
  `gmail.readonly`, `calendar.events`, `drive.file`; `calendar.rs` inserts one event with a restore path), copied
  into the earlier browser application and grown there (`calendar.rs` 753 lines with a list; `drive.rs`; `service.rs` 1 196).
* **The tools**: the earlier browser application declares `mail_search`, `mail_read`, `calendar_list`, `calendar_create`, `drive_search`,
  `drive_read`. Its `calendar_create` writes with no card and
  is a recorded departure. The earlier job-search application's `calendar_propose` is a write that waits as a card.

### The mechanism proposed

**One history, written before the act.** A history store in Casement's own data folder, taken from the earlier job-search application's journal
and episodes code. Each entry:

| Member | Meaning |
|---|---|
| `id`, `seq` | the entry and its order within the process |
| `episode` | the turn, run or maintenance episode it belongs to |
| `actor` | `person`, `lumi`, `agent`, `page` or `host` |
| `agent` | for `actor: agent`: the agent's id, role and alias at that moment |
| `kind` | `intake`, `call` (Lumi calls an agent), `tool`, `card`, `applying`, `host`, `end` |
| `label` | the fixed words of the host's table, in the person's locale |
| `object` | the kind of thing acted on (`calendar`, `mail`, `drive file`, `page`, `vault`), never its content |
| `started_at`, `ended_at` | UTC, milliseconds; `ended_at` empty while it runs |
| `status`, `code` | `running`, `ok`, `failed`; the code of a failure |
| `counts` | for a read of the person's data: found, read, each outcome; nothing else of the list |

The entry is committed as `running` before the operation starts. A commit that fails stops the operation
(`presence.step_unrecorded`). The ending completes the same entry. An entry found `running` at the next start is
completed as `host.interrupted`. No argument, result, prompt, mail subject or file name is stored: the reading list
and the detail line are drawn on the person's screen from the tool's own result and are not written.

**One source for the live line and for the History screen.** The panel's line "Altair · Agenda: reading the calendar"
and the History row are drawn from the same entry. There is no second event stream that could say something the
record does not hold.

**The History screen.** A tile on Home opens it in a tab: days, then episodes of the day, then their entries, with a
filter by actor and by agent. It reads the store through one command. It is the person's surface only: no Lumi tool
reads it and nothing sends it.

**The agent.** One descriptor in the library's registry: role `agenda`; alias given by the library's pool of star
names; read tools `calendar_list`, `mail_search`, `mail_read`, `drive_search`, `drive_read`; may propose
`calendar_create`; excluded: anything that sends. Lumi stays the one the person talks to; when the question is about
the agenda, mail or files, Lumi says which agent it calls, the agent runs its reads, and the agent's answer is shown
under its name. A calendar event is a card the person confirms (L2), never a direct write.

**The connector.** One crate for Google, not a third copy: the platform's rule is that shared code lives in its own
repository under `inovacc-shared` and is consumed as a pinned submodule (`B:\platform\AGENTS.md`, "Where things
are"). No `inovacc-shared/google` exists today. It is made from the earlier browser application's copy, the larger one, and Casement consumes
it. The earlier job-search and browser applications keep their copies until their own sessions move.

**The connection to Google.** The person connects once, in the system browser, through the connector's loopback flow.
The refresh token is kept in Casement's vault. Whether a token already in a donor's vault can be brought by a vault
transfer row, so that no new consent is needed, is not known yet and is checked in the connector slice.

## Goals vs. Non-Goals

* **In-Scope Goals:**
  * G1. Every tool call, every card, every call of an agent and every host operation done for Lumi has a history
    entry written before it starts, with actor, agent, period and ending.
  * G2. The history survives a restart, and an entry cut by a crash is closed as interrupted.
  * G3. The panel shows the running entry with the agent's alias and role; the History screen lists past ones.
  * G4. The agenda agent answers a question about the calendar, mail or Drive files with its reads listed.
  * G5. A calendar event is created only from a confirmed card.
  * G6. One Google connector crate for the platform.
* **Out-of-Scope Non-Goals:**
  * Any change to the Lumi specification. That is H-187's path, in the specification's repository.
  * Other calendar providers, calendar update and cancel, Google Tasks (no donor has them; the scopes are the three
    above).
  * Sending mail, sharing a file, or any other outward act by the agent.
  * A second agent. The registry and the history are built for many; one is delivered.
  * The two-process split (DL-1). The history store has one owner, the role that runs the engine, so the split moves
    it without changing it.
  * Sending the history anywhere, or a Lumi tool that reads it.

## Alternatives Weighed

* **A. Keep steps in the panel's lane only** (40 steps in memory, `host/src/progress.rs`, `LANE_STEPS`). Rejected by
  author: nothing survives a restart and there is no history to read.
* **B. A text log.** Rejected by author: the specification asks for a record with a lifecycle (committed before,
  completed after, closed as interrupted), a listing and a declared retention. Lines of free text give none of them.
* **C. A new audit store beside the journal and the records.** Rejected by author: the unification design says steps
  go through the library's step recorder "written durably, so there is no second journal"
  (the earlier umbrella design).
* **D. Copy `crates/google` into Casement.** Rejected by author: it would be the third copy, against the platform's
  rule on shared crates.
* **E. Build the agent first and the history later.** Rejected by author: the agent's first read of a calendar would
  be an unrecorded act, which is the thing the operator's rule forbids.
* **F. Write the agent's name into the step label** ("Altair is reading the calendar" as one string). Rejected by
  author: the label is the host's fixed table (R-22.11); the actor is a member of the entry, so the history can be
  filtered by agent and an alias changed later does not rewrite old labels.

## Key Decisions & Staging for Next Steps

Decisions carried into the draft:

1. The history is the host's record; it adds actor, agent and end time now, and cites H-187 for their status.
2. Write before act; no entry, no operation.
3. One entry feeds both the live line and the History screen.
4. The history and the durable records come from the earlier job-search application's code, not from new code.
5. The connector becomes a shared crate.
6. Calendar writes are cards.

Slices, each ending with something the operator can open:

| Slice | What | Done-signal |
|---|---|---|
| A1 | Durable records (the earlier job-search application's SQLite store) and the history store with a real step recorder | after a turn that reads a page, and a restart, the History screen lists that turn's entries with their times |
| A2 | Host operations as `maintenance` episodes: the profile import, the vault transfers, the credential adoption, the platform file copy | a first start lists those four operations in History |
| A3 | The shared Google connector and the connection | the person connects once; History shows the connection as a host operation, with no token in any entry |
| A4 | The agenda agent with its read tools and reading lists | "what do I have tomorrow?" is answered under the agent's alias, and History shows Lumi's call and the agent's read |
| A5 | The calendar proposal as a card | a proposed event waits as a card; confirming it creates the event and both steps are in History |

Open points for the reviewers to attack:

* Two stores (a day file per day for the journal, SQLite for records and episodes) or one. The earlier job-search application has both.
* What the History screen shows for an entry whose detail line was never written: only the kind of object.
* How large the history gets, and the retention to declare (the earlier job-search application: 30 days for the journal).
* Whether recording `actor: person` presses, as the earlier application does, belongs here or is a different record.
* The cost of making the shared crate now against the cost of a third copy.
