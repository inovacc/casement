# Casement as a platform: one shell, one process per domain

* **Author:** the operator (owner of the decisions); drafted by the Casement session
* **Date:** 2026-11-21
* **Status:** draft 2, after three Goldfish readings of draft 1 (`platform-architecture/goldfish_review_report.md`)
* **Source:** the operator's directive of 2026-11-21, word for word in `platform-architecture/directive.md`. Its
  sections are cited as D-3, D-5 and so on
* **Amends:** the earlier umbrella design (removed from this repository) and `agenda-agent-and-audit.md`. Where this document and either
  of them disagree, this one holds. Section "Every earlier id" gives the fate of each of their deliverables

## Overview

Casement stays one installed application with one window. Inside, it becomes a platform: a **shell** that draws the
window, supervises processes and is the only opener of stored data, and one **runtime** per business domain, each its
own operating-system process, started the first time it is needed. A domain never touches another domain's code or
data; it talks through versioned contracts. Lumi belongs to the platform and reaches every domain through them.

| Term | Meaning |
|---|---|
| Shell | `casement.exe`: window, tabs, Lumi's panel, tray, supervisor, broker, vault, Lumi's engine |
| Domain | A bounded context: one business area with its own rules, models and stored data. ("Context" alone stays Lumi's word for what a turn may read) |
| Runtime | The process that runs one domain: `casement-worker.exe --domain=<id>`. No window |
| Application | A tile on Home. It belongs to at most one domain; several may share one |
| Contract | The typed commands, events and stored operations a domain exposes. A Rust crate of types |
| Store crate | The statements and migrations behind a domain's stored operations. Linked only by the shell |
| Supervisor | The part of the shell that starts, watches, limits, restarts and ends runtimes |
| Broker | The part of the shell that is the only opener of a domain's database file |
| Page host | The part of the shell that owns site tabs and runs a script in one on request |

## The names

| The directive says | This repository says |
|---|---|
| (job search) | the earlier job-search application: job search and recruitment intelligence |
| (browser) | the earlier browser application: the browser, rounds, site maps, portal inventory and backup |
| [Instagram application] | the earlier Instagram application: social media, the kept posts, editorial work and insights |
| `platform.exe` | `casement.exe` |

### Domain map

| Domain | Applications today (`apps.rs:33-60`) | Owns | Talks to |
|---|---|---|---|
| `jobs` | LinkedIn, Job Search | postings, matching, companies, applications, notes | `agenda`, by its contract, for a proposed calendar event |
| `instagram` | Instagram | kept posts, media, knowledge, themes | none |
| `browser` | Browser | rounds, portal inventory, backup | none |
| `agenda` (proposed, Q-P2) | none; reached through Lumi | calendar, mail and Drive reads; calendar proposals | Google |

An application with no domain yet is a tab and a profile, and starts no runtime.

## Current state

Read at `feat/base-start` 06f8f03. One Cargo package (`src-tauri/Cargo.toml`), one process.

| Capability | State | Evidence |
|---|---|---|
| Window with tabs, Home, Lumi's panel | implemented, observed | `tabs.rs`, `lib.rs:330`; desktop-hand captures of 2026-11-21 |
| One browser profile per application | implemented, observed | `apps.rs:62-67` |
| Vault and platform credential in the parent | implemented, observed | `vault/`, `credential.rs` |
| History of every tool step, written before the act | implemented, observed on one turn and a restart | `history.rs`, `engine.rs:254-292` |
| Lumi's engine as a platform part | implemented; one job at a time | `engine.rs:231`; thread at `lib.rs:465` |
| Lumi's gate | not implemented: fixed to active | `engine.rs:266` |
| Cards | not implemented | agenda design, "The card" |
| Conversation records | in memory only | `engine.rs:206` |
| Application registry | partial: four entries in code, no domain | `apps.rs:33-60` |
| Runtime processes, supervisor, IPC | not implemented | no `Command::new` under `src-tauri/src` |
| Broker | not implemented; the shell opens `history.sqlite` itself | `history.rs:145` |
| Lazy start | partial: the first start copies profiles and vaults before the window shows | `lib.rs:423`, `lib.rs:430`; BACKLOG B-03 |
| Single instance, tray, hide on close, start with Windows | not implemented | umbrella ST-13, ST-17 |
| Workspace, shared crates, domain crates | not implemented | `src-tauri/Cargo.toml` |
| Dependency rules checked; CI | not implemented | no `.github` folder |
| Domain logic of the three earlier applications | not brought | BACKLOG B-07 |
| Whether a hidden webview keeps its timers | unverified | umbrella, alternative B |

Each existing module and where it ends:

| Module | Ends in | Why |
|---|---|---|
| `tabs.rs`, `apps.rs`, `splash.rs`, `theme.rs`, `dial.rs` | shell | interface |
| `engine.rs`, `seam.rs`, `history.rs`, `protocol.rs` | shell | Lumi is the platform's |
| `vault/`, `credential.rs`, `platform_config.rs` | shell | secrets stay with the parent; they move to `inovacc-shared/vault` under B-06 |
| `https.rs` | crate `net` | the one outbound client, used by shell and runtimes |
| `import.rs` | shell | an import from an earlier application writes whole stores, which only the shell opens |
| `observer.rs`, `watchers.rs`, `measure.rs` | shell | page host observability (B-14 stands) |
| `sitemap_host.rs`, `map_command.rs` | shell, as page host tooling | it drives a page and writes JSON files, not a store; B-16 decides whether `/map` stays |

## Gaps

**A** blocks every later slice; **B** blocks a domain; **C** is local.

| # | Gap | Sev. | Kind |
|---|---|---|---|
| G-1 | One package; no place for a contract, a domain or a runtime | A | code |
| G-2 | No runtime process | A | code |
| G-3 | No IPC | A | code |
| G-4 | No supervisor | A | code |
| G-5 | No single instance: a second shell would open the same files | A | code |
| G-6 | No broker | B | code |
| G-7 | Lumi's tool catalogue is built in code (`engine.rs:97-121`) | B | code |
| G-8 | No gate and no card path | B | code |
| G-9 | No page host a runtime can call | B | code |
| G-10 | The umbrella compiles each domain into the parent as a "service" | A | document |
| G-11 | The umbrella's windowless server with a window child | A | document |
| G-12 | The agenda design keeps the agent's tools in the shell | B | document |
| G-13 | First start does two heavy copies before the window shows | C | code |
| G-14 | No tray, hide on close, start with Windows | B | code |
| G-15 | Nothing checks dependency rules; no CI | B | code |

## Target architecture

### Processes

```text
 casement.exe                        SHELL (parent, one per user, single instance)
 +---------------------------------------------------------------+
 | window: tab strip, Home, workspace, Lumi panel                |
 | page host: site tabs (WebView2 starts its own processes)      |
 | supervisor   registry   broker   vault   scheduler   net      |
 | Lumi engine, gate, cards, history of steps                    |
 +----+-----------------+-----------------+-----------------+----+
      | stdin/stdout    |                 |                 |
      v                 v                 v                 v
 casement-worker   casement-worker   casement-worker   casement-worker
 --domain=jobs  --domain=instagram   --domain=browser   --domain=agenda
 (started on first need; no window; own PID, own job object)
```

* **Two executables of one workspace** (ADR 0001). `casement-worker.exe` links no Tauri, no SQLite and no vault. The
  directive prefers one executable in two modes and allows a dedicated binary where the first has significant limits
  (D-5). It has: with one executable the runtime would be the very binary that links the database driver, and no
  dependency rule between shell and domains could be checked.
* **The shell is the parent** (ADR 0002). Closing the window hides it to the tray; the shell keeps supervising.
* **What is lost against the umbrella's windowless server**, all of it:
  1. A crash of the shell ends every runtime. None is orphaned: each job object dies with the shell.
  2. A start with Windows loads WebView2, hidden (the umbrella's ST-17 "one process" is withdrawn).
  3. An update of the shell stops every job for its duration.
  4. Engine, history, vault and broker share a process with the webview host under `panic = "abort"`
     (`src-tauri/Cargo.toml:55`): a panic on any shell thread ends the platform. Broker and IPC handlers return
     errors and never panic; the shell registers itself for restart with Windows (slice P2d).
  5. Unattended page work rests on a hidden webview keeping its timers, which is unverified; P2d measures it.
  A supervisor that outlives the shell (a Windows service) is the directive's own next step (D-8), taken up on a
  measured need.
* A runtime is never a thread, a task or a loaded module of the shell. Lumi's engine stays a thread of the shell.

### Life of a runtime

| From | Event | To | Action |
|---|---|---|---|
| Registered | activation (a tab, Lumi, a schedule) | Starting | spawn suspended on its standard input, assign the job, send `hello` |
| Starting | `hello` answered, versions equal | Initializing | run migrations of its store if pending; send `init` |
| Starting | spawn failed, `hello` refused or timed out | Failed | record the reason |
| Initializing | `ready` | Ready | tell the interface; read its unfinished jobs |
| Ready | a request or a job starts | Busy | none |
| Busy | the last one ends | Ready | start the idle timer |
| Ready | idle time over and no holder | Draining | send `drain` |
| Ready, Busy | the person, Lumi, or the shell quitting | Draining | send `drain`; a busy runtime checkpoints |
| Draining | `drained`, or the drain wait is over | Stopped | close the job object |
| Stopped | activation | Starting | as above |
| any | exit not asked for, heartbeat lost, memory limit notified | Failed | fail its in-flight requests as retryable; record |
| Failed | fewer failures than the limit in the window, and a holder exists | Backoff | wait, doubling each time |
| Failed | no holder | Stopped | restarts at the next activation |
| Backoff | wait over | Starting | as above |
| Failed | too many failures in the window | Quarantined | tell the person in the panel and in `/runtimes` |
| Quarantined | the person starts it by hand | Starting | clear the count |

A **holder** is anything that needs the runtime: an open tab of one of its applications, a running job, a due
schedule, a task of Lumi, a pending operation. Closing a tab removes one holder and ends nothing by itself (D-8).

* Schedules are declared in the domain's registry entry and held by the shell's scheduler. A domain with nothing
  running holds no process. A schedule due while its previous run is still going is skipped and recorded; one missed
  while the shell was off runs once at the next start if its entry says to catch up.
* The shell keeps a table of domains with unfinished jobs. At start it reads the table and activates those domains
  with no tab, so nothing waits silently for someone to open the application.

### Supervision and limits

* Each runtime is in its own job object, created not inheritable, with kill-on-close and a memory limit. A memory
  limit makes allocations fail; it does not end the process. The supervisor therefore listens for the job's limit
  notification and ends the runtime on it. CPU is sampled and shown; a hard CPU cap is not set in version 1, because a
  throttled runtime misses heartbeats.
* A site tab's memory belongs to the shell's WebView2 processes, outside any runtime's job. `/runtimes` shows each
  profile's browser processes under the domain that drives them, and a profile over its limit is closed by the page
  host. This is the part of the directive's collector example (D-7) that a job object does not cover.
* Heartbeat loss is counted on the supervisor's own thread, is paused across a system suspend, and a kill that follows
  a resume does not count toward quarantine.
* Numbers (memory limit, heartbeat period and misses, hello and drain waits, backoff base and cap, failure limit and
  window, idle time) live in one configuration file in the data folder, per domain, with defaults compiled in. No
  settings screen is built for them.
* `/runtimes` lists each domain: state, PID, private memory, CPU time, restarts, last failure.
* The shell may itself be inside a job (a terminal, CI). Nested jobs are assumed (Windows 10 and later).
* A job object isolates faults and resources. It is not a security sandbox (D-7).

### IPC, version 1

* **Transport** (ADR 0004): the runtime's standard input and output, two anonymous pipes the shell creates and only
  that child inherits. There is no pipe name, no port and nothing to connect to, so nothing can take the child's place.
  One thread per direction on each side. The runtime's standard error is a third pipe the shell writes to a log file
  per domain. A runtime started by hand, with no shell on its standard input, exits.
* **Frame:** a 4-byte little-endian length, then one JSON envelope. A frame over the maximum size (configured) ends
  the runtime.
* **Envelope:** `{v, kind, id, corr, name, deadline_ms, body}`. `v` is 1. `id` is a number unique per sender. `corr`
  is the episode or job that caused the request. No field names the domain: the shell knows it from the pipe.
* **Kinds:** `hello`, `init`, `ready`, `request`, `response`, `event`, `progress`, `cancel`, `error`, `heartbeat`,
  `drain`, `drained`. Reserved for the first read too large for one frame: `chunk`, `credit`.
* **Hello:** the shell sends first, with the protocol version and the contract version it was built with. The runtime
  answers with its own. Both ship together, so the rule is equality; anything else is a refusal.
* **Deadline:** a duration from receipt. The receiver stops work at it; the sender stops waiting at it.
* **Cancel:** names an id; the answer is an error with code `cancelled`.
* **Backpressure:** each side accepts a bounded number of requests in flight (configured) and answers `busy` beyond
  it. `heartbeat`, `cancel`, `response` and `error` are never refused. Credit per stream arrives with `chunk`.
* **Errors:** `{code, retryable, detail}`. Codes: `unsupported`, `unauthorized`, `busy`, `cancelled`, `deadline`,
  `invalid`, `not_found`, `conflict`, `unrecorded`, `disconnected`, `internal`.
* **Events:** a domain's registry entry lists the events it publishes and the ones it subscribes to. The shell routes
  them. An event for a stopped domain is dropped unless its entry marks it as one that activates the runtime.
* **Authorization:** the registry entry lists what a domain may ask the shell for, each scoped: `store` (its own
  operations), `page` (its applications' profiles), `secret` (named labels), `net` (named hosts), `schedule`,
  `blob`. Anything else is `unauthorized`.
* **Secrets:** one message class that no log, step or trace may write (kept from the umbrella).
* A domain reaches another only through the shell, by a command or event the other's contract publishes.

### Persistence

* The broker is the only opener of a domain's database file. `history.sqlite` is the platform's own and stays with
  the history module. The vault's file stays with the vault.
* One SQLite file per domain, because nothing merges the earlier applications' stores into one schema (umbrella, "Stored identity
  and data"). Write-ahead logging, one writer and a small pool of readers per file.
* A contract declares **stored operations**: a name, typed parameters, a typed result, read or write. The statement
  behind each, and the migrations, are in the domain's store crate, linked only by the shell. A runtime sends a name
  and parameters, never SQL. The broker takes the domain from the pipe, so a runtime cannot name another's operation.
* A batch of operations is one transaction, and may carry preconditions ("row at this version") so a
  read-decide-write is safe without holding a transaction across requests.
* A write carries an idempotency key, stored in the same file and transaction with the result, which a repeat gets
  back.
* The audit row (domain, correlation id, operation, time) is written in that same transaction.
* Reads are materialised and bounded: a row limit per operation, with a cursor for the next page.
* Migrations run at the domain's first activation, inside Initializing, after a copy of the file.
* Files and media (the earlier Instagram application's kept posts) go through a `blob` capability: the shell owns a folder per domain and a
  runtime puts and gets by content id. An import from an earlier application runs in the shell, against the store crate.
* The store crate holds data access. A rule that needs a decision runs in the runtime.

### Registry

* Version 1 is Rust, not a file format: `App` (`apps.rs`) gains an optional `domain`, and each domain has one typed
  entry: id, contract version, limits and life cycle defaults, capabilities with their scopes, stored operations,
  events, schedules, and its Lumi block (tools with class, kinds and labels; agents with role and tools). It carries a
  version. Reading it starts nothing.
* A manifest as a file waits for an application that is not compiled in. No third-party code is loaded (D-13).
* A site pack of the umbrella (hosts, scripts, ceilings, schemas) stays a folder read at run time, named by an
  application. The guard stays in the shell. Dropping a pack still adds a site with no rebuild (umbrella G3).
* Adding a domain: a contract crate, a store crate, a domain crate, a registry entry. The shell and the worker are
  rebuilt; no existing domain is edited.

### Lumi

* Engine, gate, cards, the history of steps, the model credential, the model ledger and the secret filter are the
  shell's. The model loop runs only in the shell. A domain agent is a named owner of tools that execute in its
  runtime; it has no model loop of its own (the agenda design's non-goal stands).
* The tool catalogue is built from the registry. A tool's class comes from the shell; an entry may only ask for a
  stricter one (Lumi R-23.7).
* A tool call: the shell writes the step, activates the domain if needed, sends the request with the step id as
  `corr`, waits within the deadline, writes the end.
* **The rule that makes the audit hold across processes:** every act of a runtime with an effect outside its own
  memory is a request to the shell (a store write, a page call, a secret, an outbound request, a blob), and each
  carries a `corr` the shell issued. The shell refuses one without it (`unrecorded`). A host job's acts are recorded
  the same way: the scheduler opens the episode before it activates the domain. A runtime's pure computation is not
  recorded, and this document does not say it is.
* The engine runs one job at a time (`engine.rs:231`). A runtime never calls into the engine. A scheduled task of
  Lumi waits for the person's turn to end; the person's turn never waits for a scheduled one, which is cancelled and
  queued again.
* Lumi discovers applications and capabilities from the registry, starts a domain with no tab, relays its progress
  into the panel, and may ask for a drain.
* A card is decided only in the shell. A workflow across two domains is a task of Lumi: its state is the engine's
  records, which are in memory today (ST-06 makes them durable).
* Grants and progressive trust (umbrella, "What may happen on a page") are kept as written there; nothing here builds
  them.
* With the Lumi specification's session, recorded as LIB-59: a tool's handler in another process is not forbidden by
  the text and not described by it; the build above is recorded as an as-built reading. A step whose runtime died
  waits for the inactivity limit of R-22.24 before it is listed as interrupted, with no end time.

### Security

* A site tab reaches no command (kept).
* Outbound requests: version 1 routes none through the shell. A runtime uses the `net` crate, which allows only the
  hosts of its entry. A runtime that linked another client could bypass it; the dependency test allows a domain only
  the crates on its list, and that is the whole of the enforcement. This replaces the umbrella's "the server owns
  every outbound request" and is an accepted risk of version 1.
* A long-lived secret (a refresh token, the platform credential) never leaves the shell. A runtime receives a
  short-lived access token in the secret class.
* A process running as the same user is outside what any of this stops (kept from the umbrella).

### Continuity

* A job is a row of its domain's store: state, checkpoint, idempotency key.
* Before an act that cannot be undone outside (a send, an unsave, a created event), the runtime writes an intent
  through the broker and waits for the acknowledgement. After a crash such a job is **in doubt**: it is shown to the
  person with the intent, never repeated by the machine.
* A job marked resumable continues from its checkpoint.
* Quit order: stop the scheduler; drain every runtime within the drain wait; close the broker's files; close the
  browser profiles so sign-in cookies reach the disk; end. At the end of a Windows session the wait is cut to what
  Windows allows, and unfinished jobs are found at the next start.

### Cargo workspace

```text
 Cargo.toml            workspace: resolver 2, the release profile moved here, exclude = ["shared"]
 Cargo.lock            moved from src-tauri/
 ├── src-tauri/        package casement: the shell
 ├── worker/           package casement-worker: main only
 ├── crates/
 │   ├── ipc/          envelope, frames, the runtime-side harness
 │   ├── net/          the outbound client (from https.rs)
 │   └── broker/       opens files, runs store crates (arrives with the first stored operation)
 ├── contracts/<domain>/    types
 ├── stores/<domain>/       statements and migrations
 └── domains/<domain>/      rules, use cases, adapters
```

Supervisor, registry and scheduler are modules of the shell until a second consumer exists. A crate moves to
`inovacc-shared` when a second product needs it.

Dependency rules, checked by a test in `crates/ipc` that reads `cargo metadata` and by CI, on the full dependency
closure, by package name:

| Package | Allowed among workspace packages | Never in its closure |
|---|---|---|
| `domains/x` | `contracts/x`, other contracts, `ipc`, `net`, plus external crates on its own list | `tauri`, `rusqlite`, `libsqlite3-sys`, `broker`, `stores/*`, another `domains/*`, `casement` |
| `contracts/x` | none; `serde`, `serde_json` | anything else |
| `stores/x` | `contracts/x`, `rusqlite` | `domains/*` |
| `casement-worker` | `ipc`, every `domains/*` | `tauri`, `rusqlite`, `libsqlite3-sys`, `broker` |
| `casement` | `ipc`, `net`, `broker`, `contracts/*`, `stores/*` | `domains/*` |

## Alternatives considered

* **A. The umbrella's windowless server with runtimes under it.** Keeps "the window dies and nothing is lost".
  Rejected for now: the directive names the main Tauri application as the supervisor, and the server does not exist
  in code. It returns as the persistent supervisor of D-8.
* **B. Domains as crates in the shell.** Rejected by the directive (D-5).
* **C. One executable in two modes.** The directive's preference; rejected for the reason under "Processes".
* **D. One runtime per application.** Rejected: LinkedIn and Job Search share a domain and a store.
* **E. A named pipe per runtime.** Needs a name, an access list, a token and two process-id checks to reach what an
  inherited pair gives by construction. Rejected.
* **F. Each runtime opens its own database file.** Rejected by the directive (D-10).
* **G. gRPC on loopback.** Rejected: a listening port.
* **H. Outbound requests through the shell.** Enforced, at the cost of every domain request crossing a process twice.
  Deferred; see "Security".
* **I. A model loop inside a runtime.** Rejected: the credential, the ledger and the filter would leave the shell.

## Every earlier id

| Id | Fate |
|---|---|
| DL-0a, ST-01 | done |
| DL-0b, ST-02 | done (a71dd37) |
| ST-03 (example names) | kept, in P2a |
| ST-04 (permanent identifier, B-11), SP-D1 | kept, before P3b: the first durable domain data |
| ST-05 (model client and request check) | done in part: the client; the setup card waits for P5c |
| ST-06 (durable conversation records) | kept, P5d |
| DL-1, SP-A | withdrawn; replaced by P1 and P2 |
| ST-10, ST-11, ST-15 | withdrawn with the window child |
| ST-12 (page host) | kept as P5a: a runtime asks the shell for a page |
| ST-13, ST-16 (hide, tray, quit order) | P2d |
| ST-14 (shown only when painted) | kept, P2d |
| ST-17 (no window at a start with Windows) | withdrawn; the window starts hidden, P2d |
| ST-18 (measurements) | kept, P2d: memory at 1, 5 and 10 profiles, and the hidden webview's timers |
| DL-2, ST-20, ST-21 | done (tabs and profiles) |
| ST-22 to ST-26 (packs, guard, Home from packs, scripts, site ledger), SP-B | kept, P5b |
| DL-3: ST-30 | done in part (vault, recovery words); ST-31, ST-32 kept, P5c; ST-33 kept, P5c |
| DL-4: ST-40 to ST-43, ST-45 | kept, P3 and P6 |
| ST-44 (mail signals, calendar proposal) | kept, P7, with the `agenda` domain |
| DL-5: ST-50 to ST-53 (task runner, host jobs, model ledger, hidden restraint, tray signals) | kept, P5e |
| ST-54 (rounds) | kept, P9 |
| DL-6: ST-60 to ST-64 | kept, P8 |
| DL-7: ST-70 to ST-73 | kept, P9 |
| SP-D2 (vault and import) | kept |
| A1 | done (06f8f03) |
| A2 (first-start operations) | kept, waits on LIB-58 |
| A3a, A3, A4 | kept, P7 |
| A5 | kept, P7, after P5c |
| Umbrella CUJ 1, 3, 4, 5 | kept |
| Umbrella CUJ 2 | rewritten: a runtime is killed; the window and the other domains go on; it restarts |
| Umbrella Q5 (outbound requests leave from the server) | replaced by "Security" |
| Umbrella Q7, alternative B | settled by ADR 0002; its measurement moves to P2d |
| Umbrella Q10 | kept; item 1 (which role is the shell) is answered: there is one |
| Umbrella "Tasks": "the server runs it" | the shell's scheduler starts it; the domain's runtime runs it |
| Agenda design, "The agenda agent" | its tools execute in the `agenda` runtime; still no model loop |
| Agenda design, the history connection owned by the recorder | kept |
| BACKLOG B-01 to B-16 | kept; B-09 closed; B-11 is ST-04; B-12 closed by A1 |

## Migration

Each slice ends as something the operator sees on his machine. Nothing working is removed.

| Slice | What | Done-signal |
|---|---|---|
| P1a | The workspace as drawn; `casement-worker` that starts and exits; the dependency test; the first CI workflow. No behaviour changes | the application starts as before; `cargo test --workspace` passes with the tests of today; the workflow runs on `windows-latest` |
| P1b | `ipc`; the supervisor starts `casement-worker --domain=browser` in a job object when Browser opens; `hello`, `init`, `ready`, one `health` request; `/runtimes` | the Task Manager shows `casement-worker.exe`, no window, child of `casement.exe`; `/runtimes` lists state, PID and private memory; quitting Casement removes it. The worker does nothing yet, so this proves the plumbing only |
| P1c | Heartbeat, exit detection, restart with backoff, quarantine after the failure limit | ending the worker in the Task Manager leaves the window working; `/runtimes` shows Failed, then Ready with one restart; five kills show Quarantined and the panel says so |
| P2a | Single instance; the configuration file; the memory limit with its notification; ST-03 | a second start focuses the first; a limit set low ends the worker and it restarts |
| P2b | Holders, idle and drain; tab and runtime apart | closing the tab leaves the worker; after the idle time it stops; opening the tab starts it again |
| P2c | First start: the two copies leave the setup thread (G-13) | the window shows at once on a first start |
| P2d | Tray, hide on close, quit order, start with Windows hidden, restart registration; ST-14; the measurements of ST-18 | closing leaves the tray icon and the worker; Quit removes both; the numbers are in `docs/` |
| P3a | `jobs`: contract, store crate, domain crate; `broker`; one stored operation, the saved postings | the operator's saved postings, copied from the earlier job-search application, are listed in Job Search; counts match that application's; the worker's closure has no SQLite (the test) |
| P3b | ST-04; the rest of the earlier job-search application's import (ST-45) | umbrella CUJ 5 |
| P4 | The registry's Lumi block; a tool routed to `jobs` with the step written first; activation with no tab | "how many postings did I save this week" starts the worker with no tab open, and `/history` shows the step |
| P5a | The page host over IPC (ST-12) | a `jobs` use case reads a LinkedIn page through the shell |
| P5b | Packs, guard, scripts, site ledger (ST-22 to ST-26) | umbrella CUJ 3 |
| P5c | Gate, cards, the lock credential, sign-in fill (ST-31 to ST-33) | a proposed change waits as a card and is confirmed with Windows Hello |
| P5d | Durable conversation records (ST-06) | a conversation survives a restart |
| P5e | Scheduler, host jobs, model ledger, hidden restraint, tray signals (ST-50 to ST-53); intents and "in doubt" | a schedule due with the window hidden starts its worker; a killed job is listed on return |
| P6 | The rest of `jobs` (ST-40 to ST-43), one row per story | the operator's daily search runs in Casement |
| P7 | `agenda` (Q-P2): A3a, A3, A4, then A5 and ST-44 | "what do I have tomorrow" shows the agent's step live and in `/history` |
| P8 | `instagram` (DL-6), with the `blob` capability | a day's saved posts are kept and found |
| P9 | `browser` (ST-54, DL-7) | a round runs with the window closed |

P6 to P9 are groups of stories; each story is sliced when its group starts. Shapes that a slice fixes (the envelope,
the registry entry, a contract) are written as the types of its crates with their documentation; a separate
specification through EGM is written only for P5b (SP-B), P5c and the imports (SP-D2), which decide behaviour the
person sees.

## Acceptance and tests

| # | The directive's criterion (D-17) | Checked by | State |
|---|---|---|---|
| 1 | Start initialises no application | a test of the supervisor: its table is empty after start; the operator sees no `casement-worker.exe` | planned, P1b |
| 2 | Opening an application starts its runtime | P1b | planned |
| 3 | A crash leaves the others working | a test in `crates/ipc` kills a worker built for the test and asserts the supervisor's state; P1c on the machine | planned |
| 4 | Limits set and enforced per runtime | P2a; for a tab's memory, the profile policy of "Supervision and limits" | planned |
| 5 | Closing a tab interrupts no work | P2b | planned |
| 6 | Lumi activates with no interface | P4 | planned |
| 7 | Boundaries by dependency rules and contracts | the `cargo metadata` test | planned, P1a |
| 8 | Reusable code in scoped shared crates | the workspace | planned, P1a |
| 9 | Persistence centrally governed | the test: no SQLite in the worker's closure; P3a | planned |
| 10 | IPC authenticated, traceable, recoverable | tests in `crates/ipc`: a worker with no shell on its input exits; a request's `corr` appears in the broker's audit row; a broken pipe fails in-flight requests as retryable | planned, P1b and P3a |
| 11 | A new application needs no restructuring | adding `instagram` in P8 edits no file of `jobs` (the diff) | planned |
| 12 | What works today survives | `cargo test --workspace` and the desktop-hand walk (Home, a Browser page, one turn, `/history`) at each slice | planned, checked at each slice |
| 13 | Constraints checked by tests and CI | the workflow of P1a | planned |

The directive's interface share of 80 to 85 percent for the workspace (D-3) is the panel's present width; P2d
measures and records it.

## Traceability

| Directive | Here |
|---|---|
| D-2: isolation; multi-process; supervision; on-demand; independent lives | Domain map; Processes; Supervision; Life of a runtime |
| D-2: shared crates; contracts; persistence; modularity | Cargo workspace; IPC; Persistence |
| D-2: fault isolation; extensibility; resources; Lumi | Life of a runtime; Registry; Supervision; Lumi |
| D-3 | Processes; Current state, modules table |
| D-4 | Domain map; dependency rules |
| D-5 | Processes; ADR 0001, 0002 |
| D-6 | Life of a runtime; G-13, P2c |
| D-7 | Supervision and limits; ADR 0006; P1c, P2a |
| D-8 | Life of a runtime (holders); P2b, P2d |
| D-9 | Cargo workspace; modules table |
| D-10 | Persistence; ADR 0003; P3a |
| D-11 | IPC, version 1; ADR 0004 |
| D-12 | Lumi; ADR 0005; P4 |
| D-13 | Registry |
| D-14 | Continuity; P5e |
| D-15 | Current state; Gaps; Every earlier id; Migration |
| D-16 | this document; `docs/adr/0001` to `0006`; `docs/BACKLOG.md` |
| D-17 | Acceptance and tests |

## Open questions

| Id | Question | Default this document proceeds on |
|---|---|---|
| Q-P1 | The shell as parent, with the five losses listed | yes, as the directive says |
| Q-P2 | `agenda` as a fourth domain. The directive names three; one reviewer reads it as a shared Google connector, not a domain | a domain, after `jobs`; nothing is built for it before P7 |
| Q-P3 | Two executables in place of the directive's preferred one | yes, for the checkable boundary |
| Q-P4 | Domain ids `jobs`, `instagram`, `browser` as permanent stored names, or the area names of the umbrella's Q2 | the earlier applications' names |
| Q-P5 | LinkedIn belongs to `jobs` | yes; another domain reaches it by contract |
| Q-P6 | Outbound requests unenforced in version 1 | accepted, stated in "Security" |
| Q-P7 | Credit-based flow, streamed reads and version negotiation wait for the first need; the directive lists them (D-11) | a bounded in-flight count and equality now; the kinds are reserved |
