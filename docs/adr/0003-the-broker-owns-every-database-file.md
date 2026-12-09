# ADR 0003: the broker in the shell is the only opener of a database file

* **Date:** 2026-11-21
* **Status:** proposed, with `docs/designs/platform-architecture.md`
* **Source:** the operator's directive of 2026-11-21 (`docs/designs/platform-architecture/directive.md`)

## Context

The directive (D-10) keeps direct read and write access with the parent and forbids arbitrary SQL from a domain process.

## Decision

The crate `broker` opens every domain's database file, and only the shell links it. Each domain has its own file. A domain's contract declares named stored operations with typed parameters and results; the statements and migrations behind them live in a store crate per domain, linked only by the shell. A runtime sends a name, parameters and an idempotency key; the broker takes the domain from the pipe the request arrived on. The platform's own `history.sqlite` and the vault's file stay with their modules in the shell.

## Consequences

A runtime cannot corrupt or read another context's data. Every read of a domain crosses a process; large reads are streamed, and the first domain slice measures it. Code brought from earlier applications that calls SQLite directly (the job-search stores, the Instagram library) is rewritten against a contract when its domain is brought, which is the larger part of the cost of each domain slice.

