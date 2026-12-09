# The audit history and the agenda agent

* **Author:** the operator
* **Date:** 2026-11-21
* **Status:** draft 1, amended 2026-11-21 by `platform-architecture.md`: the agent's tools execute in the `agenda` domain's own process, and slices A3a to A5 are its slice P7. A1 is built. After three Goldfish readings of the brief (`agenda-agent-and-audit/concepts_brief.md`,
  `agenda-agent-and-audit/goldfish_review_report.md`)

## Overview

Casement keeps a history of every action Lumi, an agent of Lumi's team or the host itself performs for Lumi: who did
it, what, on what kind of thing, when it began, when it ended and how it ended. The entry is written before the action
starts, and an action whose entry cannot be written does not start. The person sees the running step in the panel and
lists past ones from the panel.

On that history sits the first named agent, the agenda agent. It owns the tools that read the person's Google
calendar, mail and Drive. Every step those tools make carries the agent's identity. A calendar event is created only
from a card the person confirms.

## The Problem

* The operator asked on 2026-11-21 for an agent for calendars and the agenda whose actions are evident as they happen
  ("el agente fulano está leyendo el calendario") and kept in the history, and for audit of every action as a rule of
  the Lumi specification ("que alguien hizo algo, que algún agente hizo algo, en qué periodo de tiempo").
* Casement records nothing today. Its step recorder raises a counter and does nothing else
  (`src-tauri/src/engine.rs:166-176`). The library calls that a silent mode (R-22.58;
  `shared/specs/lumi/core/rust/host/src/presence.rs:12-13`). BACKLOG B-12.
* Casement has no agent, no Google connection, no card and no gate (`engine.rs:95-119, 256`: one read tool, the gate
  state fixed to active).

## What binds, and what is only proposed

Binding (Lumi specification, main at 096430d): L30, L2, L10, R-22.5, R-22.53 to R-22.58, R-22.8, R-22.24, R-22.52,
R-19.103, the step and episode shapes of `22` sections 6.1 and 6.2, the counts record of 6.5.

Proposed, not binding until the operator decides it in the specification's own session: **H-188**, section 5.12 of
`spec/22-presence.md`, rules R-22.63 to R-22.67, question Q-22.11 (branch `feat/harness-learning` of
`inovacc-shared/specs`, commit 10da649). It gives a step two optional members, `actor` (`{kind, id, name}`, kind one
of `person`, `lumi`, `counterpart`, `host`, `team_agent`) and `ended_at`; says a step is written at most twice and
never rewritten; has the history listed from the panel; and adds no kind for receiving. Casement builds toward it and
keeps what it adds **beside** the step, so nothing here departs from the committed text.

## Goals

* G1. Every tool call the dispatch starts, every host operation done for Lumi inside an open context, and every call
  of the agent has a stored step written before it starts.
* G2. Each stored step has, beside it, the actor and the end time.
* G3. The history survives a restart. A step left running by a dead process keeps an empty end time and is listed as
  interrupted; no end is invented (R-22.24).
* G4. The panel lists the stored episodes and steps of a day through a host command. Reading the list records no step.
* G5. The agenda agent's reads of calendar, mail and Drive appear under its identity, live and in the list.
* G6. A calendar event is created only from a confirmed card.

## Non-Goals

* Changing the Lumi specification, or treating H-188 as decided.
* A team agent with a loop and a model of its own (`26` section 24.1). The library's team module is a router over
  hand-written agents: `Agent::handle` takes and returns text, the mandate is fixed read-only, and its event sink
  cannot refuse a call (`team/src/agent.rs:61-111`, `orchestrator.rs:89-124`). That agent is a design of its own. The
  distance from 24.1 is recorded as an as-built reading.
* Parallel agents. One engine thread runs the jobs in order (`src-tauri/src/lib.rs`, the `lumi-engine` thread).
* The person's own activity (presses, addresses visited). the earlier job-search application's journal records that; it is a different record,
  it holds content, and it refuses nothing. It is not brought by this design.
* Durable conversation records (story ST-06) and the History tile with filters. They come after.
* Other calendar providers, calendar update and cancel, Google Tasks, sending mail.
* Recording the first-start host operations (profile copy, vault transfers, credential adoption) as presence
  episodes. Without an approved `presence` declaration a graphical host writes no episode outside an open context
  (R-22.52, R-19.103), and the first declaration needs a credential that a first start does not have yet. This is a
  question for the operator in the specification (LIB-58). Until he answers, those operations are listed in a host
  record of their own (slice A2), not as presence episodes.

## Open Questions

| Id | Question | Default this document proceeds on |
|---|---|---|
| Q1 | Does the operator decide H-188 as written? | Build beside the step; moving the two members into it is mechanical |
| Q2 | First start with no credential: how is a host operation done for Lumi recorded? (LIB-58) | A host record, not an episode |
| Q3 | Is the Google connector a shared repository now, or a path crate first? | Its own slice (A3a), off the agent's path; see Alternatives D |
| Q4 | Are `google:client` and `google:token` among the entries the vault transfer copied from the earlier browser application? | Checked in A3 by entry name only, never by value |
| Q5 | The OAuth client's publishing state. In Google's testing mode a refresh token expires after 7 days | The person connects again when it expires; stated in the connection card |

## Critical User Journeys

### CUJ 1: What did Lumi do?

The person asks about the open page. The panel shows the step "Read the page" running, then ended. The person types
`/history`. The panel lists today's episodes; under this turn: actor Lumi, label, start, end, status, size.

### CUJ 2: The window died

A step is running and the process is killed. At the next start `/history` shows that step with no end time, marked
interrupted, in an episode marked interrupted.

### CUJ 3: The history cannot be written

The history file cannot be opened or a write fails. The tool call is not started; the turn answers with
`presence.step_unrecorded`. Nothing was read and nothing left the machine.

### CUJ 4: What do I have tomorrow?

Lumi's model calls `calendar_list`. The panel shows the step under the agent's alias and role, with the reading list
under it (what was searched, how many found, one line per event with its identifying fields). `/history` shows the
step with actor `team_agent`, the agent's id and its name as the registry held it then, and the counts.

### CUJ 5: Put it in my calendar

Lumi's model calls the write tool. Nothing is written to Google: a card appears with the event. The person confirms
with the lock credential. The event is created under an id derived from the card, so a repeat cannot create a second
one. History shows the card step (actor: the agent as proposer), the decision (actor: person) and the applying step.

## Technical Plan

### The history store

One SQLite file of its own, `history.sqlite`, in Casement's data folder beside the vault; not the records file, so a
records batch never delays a step. Ported from the earlier job-search application's episodes module (358 lines; one transaction
before the act, an upsert at the end, counts only) and the fail-closed begin of `src-tauri/src/host_steps.rs:432-450,
551-579`. Not ported: the journal, the per-person retarget, the earlier application's guard log.

Three tables:

* `episode`: the shape of `22` section 6.2 (id, kind, origin, title key, state, started_at, ended_at, outcome, code,
  session).
* `step`: the shape of section 6.1 (id, episode, seq per episode, at, recorded_at, direction, kind from the closed
  set, **label key** not the rendered words, status, bytes, code, basis) plus the fold count of R-22.56.
* `step_host`: the host's record beside the step, keyed by step id: `actor_kind`, `actor_id`, `actor_name` (as the
  registry held it when recorded), `agent_role_id`, `agent_role_version`, `ended_at`, `parent_step`, `object_kind`,
  and the reading counts of section 6.5.

Rules:

* One connection, owned by the engine thread's recorder; its lock is never held across a tool call. Busy timeout
  250 ms; a timeout is `presence.step_unrecorded`.
* A step row is written twice at most: at `begin` as `running`, and at `end`. After that it is never updated.
* At start, a step found `running` is left with `ended_at` empty; its episode's state becomes `interrupted`. No end
  time is written. While the process runs, a step with no ending for the inactivity bound of `22` section 10 is
  shown as interrupted the same way.
* Ids continue after a restart (the next id is stored).
* Retention: category `episode`, 30 days (the earlier job-search application's declared value), pruned
  at start.

### Where each member comes from

The library's `StepStart` gives `{tool, label, kind}` and nothing else (`host/src/presence.rs:50-59`).

| Member | Source |
|---|---|
| episode | the host mints one id per job before the send and builds the recorder for it; `session` is filled after the send |
| label key, kind | `StepStart` |
| object kind | the registry's declared `kinds` of that tool |
| actor | `lumi` by default; `team_agent` when the tool id is in an enabled descriptor's `read_tools` or `may_propose`; `host` for a host operation; `person` for a card decision |
| started, ended | the host's clock at `begin` and at `end` |
| counts | `ReadingList::counts` handed to `end` |

A call the dispatch refuses before the recorder runs (per-round cap, unknown tool, not offered:
`tools/src/dispatch.rs:415-435`) has no step. G1 says "every call the dispatch starts" for that reason; the gap is in
the as-built reading.

### What is drawn, and from what

* A running tool step: from the progress event, as R-22.59 says, with the alias and role added by the host from its
  registry. The progress event itself is unchanged (L10).
* The reading list and the detail line: from the tool's result at `end`, on the person's surface only, never stored.
* `/history [day]`: a host command of the panel whose answer is a note of the app, read from the store alone. When a
  live line and the store disagree, the store is what the list shows.
* The panel library has no member for stored steps, a reading list or a card
  (`shared/specs/lumi/core/web/panel/src/host.ts:75-107`). Until it has, Casement draws them in a host strip under
  the panel's lane. The requests are with the specification's session (LIB-58).

### The agenda agent

A descriptor (`26` section 24.1) in the library's registry: role `agenda`, provenance `preloaded`, read tools
`calendar_list`, `mail_search`, `mail_read`, `drive_search`, `drive_read`, may propose `calendar_propose`, excluded:
every send. The host takes its alias from the library's pool before registering, and stores the pool and the
descriptor with its state history in `history.sqlite`, restoring them before any registration, so an alias is never
handed out twice (`team/src/alias.rs:58, 114`; `registry.rs:120-153, 216-224`).

The agent is the named owner of those tools inside Lumi's one engine. Lumi's model calls them; the recorder stamps
the agent on their steps. There is no second model loop, so a question costs the same number of model requests as
without the agent. The tool results come from other people (mail, invitations): they reach the model inside the
library's envelope that says the text is data.

### The Google connector

* Reads: the earlier browser application's functions (its Google crate: `mail_search`, `mail_read`, `calendar_list`,
  `drive_search`, `drive_read`; no dependency on a product's domain crate).
* The calendar write: the earlier job-search application's `insert_event`: the event id is
  derived from the proposal, a repeat answers 409, a restore is audited. The earlier browser application's `create` uses a random id and is
  not taken.
* Scopes: `openid email gmail.readonly calendar.events drive.readonly`. `drive.file` sees only files the app made
  (the earlier browser application's OAuth module). A token made under the earlier job-search application's scope set lacks `drive.readonly`;
  the person connects again.
* The client is the person's own Google Cloud desktop-app JSON. Both earlier applications keep it and the refresh token as vault
  entries `google:client` and `google:token`. Casement's transfer put the browser application's entries in a group of their own, and
  `Vault::get` reads only the group `sites` (`src-tauri/src/vault/vault.rs:31, 737-746`), so A3 adds a read by group.
  A token works only with the client that issued it.
* Crates already on the platform's lists (a messaging-shell `gmail` crate, the gogcli ports, a credential-service `google` crate) are not in `inovacc-shared` and are not the earlier applications' code; they
  are named here and not used.

### The card

Casement has no card path. Slice A5 is story ST-44 with history entries: it ports the earlier job-search application's confirm path and lock
gate (`crates/lumi/src/calendar.rs`, `confirm.rs`, `writes.rs`; `registry.rs:307-317`), declares `calendar_propose`
as a write, and commits the derived event id into the step's host record before calling Google, so a restart settles
the step by reading that id.

## Alternatives Considered

* **A. The lane only** (40 steps in memory). Rejected: nothing survives a restart.
* **B. A text log, or the earlier application's journal as the store.** Rejected: the journal appends lines, returns nothing to its
  caller and never stops an act (`journal.rs:380-426`); it cannot hold "no entry, no operation".
* **C. One file for records and history.** Rejected: the earlier application shares the file with a 5 s busy timeout; a step must be
  drawn within 1 s (`22` section 10).
* **D. A third copy of the Google crate inside Casement.** Rejected by the platform rule on shared crates. One
  reviewer proposed a path crate with a later extraction; the rule wins, and the extraction is slice A3a.
* **E. The agent first, the history later.** Rejected: its first read would be an unrecorded act.
* **F. The agent's name inside the label.** Rejected: the label is the host's table (R-22.11); the actor is its own
  member, and a changed alias must not rewrite old rows.
* **G. The library's Orchestrator with the decision model as router.** Rejected for now: it runs outside the engine's
  turn, so log-before-send and the loop bounds (L4, L9) would not cover it.
* **H. The agent as a second engine behind one read tool.** Deferred: it doubles the model requests of a question
  and needs caps that are not decided (Q-14.8).
* **I. A History tab on Home.** Rejected for now: a separate surface for Lumi's activity needs evidence the panel
  cannot carry it (R-22.8).

## Non-Functional Requirements

* A `begin` returns within 250 ms or the call is refused.
* The store holds no argument, result, prompt, subject, file name, address or token. A test greps a history written
  by a turn over a page with known text and finds none of it.
* A failed open of the store at start: no turn runs, and the panel says `presence.step_unrecorded`.

## Work Breakdown

| Slice | What | Replaces or precedes | Done-signal |
|---|---|---|---|
| A1 | `history.sqlite`; a real step recorder; the interrupted rule; `/history` | precedes ST-14; closes B-12 | after a turn that reads a page, and a restart, `/history` lists that step with actor, start, end, status |
| A3a | The Google connector as `inovacc-shared/google`, pinned as a submodule | new | the crate's own tests pass in its repository; Casement builds with it |
| A3 | The connection: read `google:client` and `google:token` by group, or the connect flow | needs A3a | the connection's standing is shown, and History holds no token |
| A4 | The agenda descriptor, the alias pool persisted, the five read tools with their reading declarations, the host strip | needs A1, A3 | CUJ 4 |
| A5 | The calendar card (ST-44) | needs ST-33 (the lock credential) | CUJ 5 |
| A2 | The first-start operations in a host record | waits on Q2 | a first start lists them |

ST-04 (the permanent identifier, B-11) is not required first: `history.sqlite` moves with the data folder.

An as-built reading under `docs/lumi/conformance/` is written with A1, listing: the two members kept beside the step
(H-188), refused calls with no step, `thinking` with no recorded step (a library gap), the agent as a tool owner
(24.1), the host strip (panel gaps).
