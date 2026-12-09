# ADR 0002: the shell is the parent and the supervisor

* **Date:** 2026-11-21
* **Status:** proposed, with `docs/designs/platform-architecture.md`
* **Source:** the operator's directive of 2026-11-21 (`docs/designs/platform-architecture/directive.md`)

## Context

The earlier umbrella design (removed from this repository) put a windowless server at the root and the window in a child, so that a dead window lost nothing. Neither process exists in code. The directive (D-3, D-5) names the main Tauri application as the shell and as the process supervisor, and puts the business logic in runtimes.

## Decision

The process the person starts is the shell: it draws the window and supervises the runtimes. Closing the window hides it to the tray; the shell keeps running. The umbrella's server and window roles are withdrawn.

## Consequences

The tree that runs today is already this shape, so nothing is rebuilt. Lost against the windowless server, all of it: a crash of the shell ends every runtime (each job object dies with it; none is orphaned); a start with Windows loads WebView2, hidden; an update of the shell stops every job for its duration; engine, history, vault and broker share a process with the webview host, so a panic on any shell thread ends the platform; unattended page work rests on a hidden webview keeping its timers, which is unverified and measured in slice P2d. The shell registers itself for restart with Windows. A supervisor that outlives the shell, as a Windows service, is the directive's own next step (D-8) and is taken up when a measured need appears.

