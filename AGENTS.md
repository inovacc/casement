# AGENTS.md — casement
<!-- rev:017 (RFC 3339) 2026-12-24T13:58:06Z -->

One Windows desktop workspace where each web platform (LinkedIn, Instagram and others) runs as a plugin in its own tab, like an installed application, with the Lumi assistant beside it

## Why it exists

Several browser-centred applications repeated the same shell, tabs, page reader and Lumi panel; one application holds them all and each platform becomes a plugin

## Who uses it

The operator and people who manage, read and act on their accounts on web platforms

## What it is

- Stack: tauri
- Build output: a desktop application
- Repository: github.com/inovacc/casement

## Said in the brief

- Base: the Tauri host example of the Lumi specification (inovacc-shared/specs, lumi/example/lumi-host)

## Build, test, run

This is an existing Tauri 2/Cargo workspace with a Vite frontend. On Windows, run `task ui:install`, then `task run:dev` from the repository root (`task ui:dev` serves only the Vite frontend; `task --list` shows every task, including `task ui:build`, `task test` and `task check`). Build output stays outside the repo: set `CARGO_TARGET_DIR` in the session environment before calling `task`. `task check` (fmt:check, lint, ui:test, test, test:crates) is the gate before a pull request; `task build`, `task test` and `task lint` run `task prepare` first, which makes the files the Rust build reads but git does not hold (frontend dependencies, the page watchers bundle, the Lumi tokens stylesheet), so a fresh checkout or worktree builds with no step by hand. Follow `B:platformAGENTS.md` before any build.

## Integration state

Lumi and the `jobs` domain are in the shell. Job Search reads saved postings and LinkedIn listings through the registered `jobs` runtime and guarded page pack. The Instagram and browser domains, brought from earlier applications, are not yet fully registered Lumi domains. Casement's Gmail API search and read run in the app with natural-language requests; search completeness, repeated-search cache reuse and batch-read reliability remain unproven. `/mail search` remains the offline Takeout path. Track delivery in `docs/BACKLOG.md` and `docs/BUGS.md`.

## Rules

The operator's global rules apply (`~/.claude/CLAUDE.md`): Windows first, a working application before scaffolding, only the operator declares a result green.

- **A gap is a bug, always (operator, 2026-11-28).** Whatever Casement or Lumi cannot do when it is asked (a page control it cannot press, a limit that refuses the input, a step a person or the desktop hand had to do) is a row in `docs/BUGS.md` in the same turn, with what was asked, where, and what failed.
- **A desktop automation tool does not cover Casement's gaps (operator, 2026-11-28).** A gap between Casement and a page is closed inside Casement, by its own hand commanded by Lumi (`docs/BACKLOG.md` B-89), and sessions reach Lumi through the agent-to-Lumi channel (B-90). Until those exist, a desktop-automation act in Casement is still filed in the desktop-hand log, and the gap it covered is a BUGS.md row.
- **Lumi orchestrates, it never executes (operator, 2026-12-08; hard rule, not negotiable).** *"Lumi es el ecosistema y Lumi como tal es un orquestador. El trabajo de él es ser el manager, control center, control plane y nunca el agente que ejecuta operaciones. Para eso la especificación muestra que hay una serie de subagentes que se encargan de cada uno su tarea."* Lumi decides, delegates to an agent that has one task, follows it and reports its state. A download, an upload, a long job or a change is never done inside Lumi's turn nor by a Lumi command that does the work itself; the person sees the state of the work in the main panel. In the Lumi specification: `docs/HISTORY.md` H-206, question Q-31.23.
- **State goes in the database, never in loose files (operator, 2026-12-08; hard rule).** *"Todas las aplicaciones tienen que notificar a la base de datos que están activas, cuándo fue la última vez que fue logada y toda la métrica necesaria. Todas. No quiero archivos regados para operaciones que caben dentro de una base de datos."* Every application in Casement records in the application's database that it is active, when it was last signed in, and its measures (runs, counts, cursors, results). A file is only for what a database does not hold: media, a downloaded document, an export the operator asked for. New code writes no state file; an existing one is a row in `docs/BUGS.md` until it is moved. **One database manager (operator, same day):** the parent process, the first one born, is the only one that opens the database; every child process reaches it through interprocess messages to the parent (`docs/BACKLOG.md` B-106).
- **No browser of the user, ever (operator, 2026-12-08).** In Casement's context the use of any browser of the user is strictly forbidden: Chrome, Edge, Firefox, their profiles and sessions, by any route (a browser tool, a desktop capture, click or keystroke on a browser window, a debug port, a script). Casement is the browser for AI: everything inside Casement may be driven, damaged and rebuilt, and nothing outside it is touched. A page the work needs (ChatGPT and its "Casement" project, Jira, Gmail, any site) is opened in a Casement tab. When Casement cannot open, show or read it, that is a row in `docs/BUGS.md` and the work does not move to the user's browser. Every brief written for another agent carries this rule. Found that day: an agent read a ChatGPT conversation in the operator's Chrome through a desktop automation tool instead of in Casement's ChatGPT app.
- **Every test of a release version starts from a `cargo install` (operator, 2026-12-24; hard rule).** *"Toda prueba tiene que partir de un cargo install. O sea, cualquier cosa que tú vayas a probar con una versión de release, tienes que hacer un cargo install previamente."* Nothing is tried on the binary of the build folder or on a copy of it: `task install` (the frontend, then `cargo install` of the worker and of the application, into the root Cargo installs to) and then `task run:cargo`, which starts the installed binary. Casement must not be running while `task install` runs: Windows does not replace a binary in use. `task run:release` and `task run:release:copy` are deprecated from this date and stay until 2027-01-24 for what still calls them; no new proof names them.

## DLV-1 profile

Drafted 2026-12-13 by the waves run (`docs/waves/2026-12-13-waves.md`) from what this repository states; the operator corrects any line.

1. **Product path:** the running Casement, driven through the agent-to-Lumi channel `casement --lumi "<line>" --lumi-reply <name>`; the answer is `<name>.txt` in the agent folder of the data root (`Taskfile.yml`, task `lumi:say`; `src-tauri/src/agent_lumi.rs:23`). A wave's build runs with `task run:built` (`Taskfile.yml`, `run:built`); a published release with `task run:portable DIR=<unpacked folder>`. What only a window shows is seen through Motus in agent mode.
2. **Ship and rollback:** a release is the tag `v<version>` on `main`, built and published only by GitHub Actions (`docs/RELEASING.md:4-9`); the operator's machine runs the unpacked portable of that release. Rollback: the previous release's portable or installer, kept on the releases page.
3. **Gate:** `task check` (fmt:check, lint, ui:test, test, test:crates; `Taskfile.yml`, `check`), slow: once per wave. Long-command threshold: not stated.
4. **Real data:** reads run on the live data root (`D:\casement` on the operator's machine, `src-tauri/src/paths.rs:3-19`). A proof that writes runs on an isolated copy: with Casement stopped, `database.sqlite` copied into a folder of its own, and Casement started with `CASEMENT_DATA` set to that folder (`src-tauri/src/paths.rs:15`); the pages' signed-in profiles stay where they are (`src-tauri/src/apps.rs:458`).
5. **Standing go:** merging its own pull requests (operator, 2026-12-04). **Releases (operator, 2026-12-16, replaces the standing go of 2026-12-12):** *"si tenemos público consumiendo, le estamos dando mierda … una release que de aquí a unas horas o unos días va a ser cambiado."* A change is tried on a local build on this machine, installed with `task install` and started with `task run:cargo` (operator, 2026-12-24: every test of a release version starts from a `cargo install`), never by publishing. A release groups the changes Dyam has confirmed on that local build, and only those; it is never cut to try a hypothesis or to carry one fix. Measured that day: 3 releases published (0.3.13, 0.3.14, 0.3.16) and 3 more tagged (0.3.15, 0.3.17, 0.3.18: two stopped by a stale `Cargo.lock`, one cancelled), 16 published since 2026-12-09.
