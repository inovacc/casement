# Casement, Lumi: Instagram's start-up collection against L27

<!-- As-built record. Read 2026-12-08 by the casement session (Claude, the author of the code read; Codex did not read
it) at casement commit 36d7b54 plus the change this file is committed with (branch feat/jira-rovo-extension), measured
against the specification commit e2eed7b (inovacc-shared/specs, origin/main). Not edited in place after this date; a
later reading is a new file. A reading is never a verdict. -->

## The rule

L27 (`spec/00-overview.md:140` at e2eed7b): "No event authorizes a mutation. No event, regardless of source or origin,
constitutes authorization for a protected mutation; an event may trigger an investigation or an authorization request
and never grants execution authority by itself."

## What the host does

`src-tauri/src/instagram.rs`, `at_start`: 90 seconds after the application starts, when Instagram has been collected
before on this machine, it reads the saved list, downloads the files of the new posts, and takes off Instagram's saved
list every post whose proof on disk holds, at most 150 a start (`RUN_CAP`). Taking a post off the saved list changes
the operator's account. The event that starts it is the application's start; nobody asks in that moment.

## Status

**DEVIATES** from L27, by the operator's order.

The operator's words, 2026-12-08: *"vamos a crear un job, una acción persistente que automáticamente cuando Casement
abra y esté configurado Instagram, hacer ese download"*; told that the job would read and download only because of
this rule, he answered: *"Que también libere solo, anota la excepción."* His standing reason, 2026-11-25: *"¿para qué
yo hago salvar post? … lo hago para que Casement detecte el post, lo baje a la máquina y lo desmarque en mi cuenta de
Instagram."*

What bounds the mutation in the host: only a post whose files are all on this machine is taken off; one release at a
time (`RELEASING`); the run stops when the page goes to the sign-in or Instagram limits the account (`stop_of`).

## What is owed

- The specification does not hold this exception. Whether L27 gains a standing authorization given once by the
  operator for a named mutation, or the host stays a recorded deviation, is a decision for the specification's own
  process. Not raised there yet: on 2026-12-08 the specification's local base was ahead of its remote and no branch
  could be opened from it.
- Not compiled and not run at this commit.
