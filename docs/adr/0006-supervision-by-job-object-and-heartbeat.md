# ADR 0006: supervision by job object, limit notification and heartbeat

* **Date:** 2026-11-21
* **Status:** proposed, with `docs/designs/platform-architecture.md` (draft 2)
* **Source:** the operator's directive of 2026-11-21 (`docs/designs/platform-architecture/directive.md`)

## Context

The directive (D-7) asks for limits enforced by the operating system and not only by periodic monitoring, crash and
hang detection, restart with backoff, crash-loop detection and no orphans.

## Decision

Each runtime runs in its own Windows job object with kill-on-close and a memory limit. The supervisor listens for the
job's limit notification and ends the runtime on it, because a memory limit alone only makes allocations fail. A hang
is detected by a heartbeat on the pipe, counted on the supervisor's own thread and paused across a system suspend.
Restart doubles its wait; a failure limit inside a window puts the domain in quarantine. No hard CPU cap is set in
version 1.

## Consequences

No runtime outlives the shell. A site tab's memory is in the shell's WebView2 processes, outside every job; it is
attributed per profile and governed by closing the profile. A job object is not a security sandbox. Alternatives not
taken: sampling only (the directive rules it out), an AppContainer per runtime (a sandbox, more than version 1 needs),
a CPU rate cap (a throttled runtime misses its heartbeat).
