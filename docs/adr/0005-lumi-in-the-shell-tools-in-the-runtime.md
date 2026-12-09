# ADR 0005: Lumi belongs to the shell; a domain's tools execute in its runtime

* **Date:** 2026-11-21
* **Status:** proposed, with `docs/designs/platform-architecture.md` (draft 2)
* **Source:** the operator's directive of 2026-11-21 (`docs/designs/platform-architecture/directive.md`)

## Context

The directive (D-12) makes Lumi a platform capability that discovers applications, starts their runtimes and delegates
to domain agents without bypassing a domain's rules or the authorization. Lumi's rule that nothing happens unrecorded
(L30, R-22.58) is enforced today by a recorder in the process that holds the engine.

## Decision

Engine, gate, cards, history, the model credential, the model ledger and the secret filter stay in the shell, and the
model loop runs only there. The tool catalogue is built from the registry. A tool call is written as a step in the
shell and then sent to the domain's runtime. Every act of a runtime with an effect outside its own memory is a request
to the shell that carries a correlation id the shell issued; the shell refuses one without it. A domain agent is a
named owner of tools; it has no model loop.

## Consequences

The audit holds across processes without trusting a runtime. A runtime's pure computation is not recorded. Lumi works
with no tab open. The Lumi specification does not describe tools in another process; its session recorded the
questions as LIB-59 and this build is an as-built reading. An agent with its own model loop in a runtime needs a later
decision.
