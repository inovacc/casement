# ADR 0001: a dedicated worker executable

* **Date:** 2026-11-21
* **Status:** proposed, with `docs/designs/platform-architecture.md` (draft 2). It replaces the first text of this
  number, "one executable, two modes" (commit 2f2fa6e)
* **Source:** the operator's directive of 2026-11-21 (`docs/designs/platform-architecture/directive.md`)

## Context

The directive (D-5) asks for one operating-system process per business domain. It prefers one executable started in
different modes, and allows dedicated worker binaries where that brings significant limits. Draft 1 of the design took
one executable. Three independent readings found the same defect: the runtime would then be the binary that links
Tauri, the vault and the database driver, so "a runtime links no database driver" would be false, and the rule "the
shell never depends on a domain" could not be checked, because shell and worker entry would be one Cargo package.

## Decision

Two executables of one workspace: `casement.exe` (the shell) and `casement-worker.exe --domain=<id>` (a runtime). The
worker's dependency closure holds no Tauri, no SQLite and no vault, and a test of the workspace asserts it.

## Consequences

The boundary is real at the level of the process, not only of the source. Two files are built and shipped; the shell
finds the worker beside its own executable. A development run builds the worker before the shell starts. The
directive's preferred form is not taken; the operator may overrule this (design, Q-P3).
