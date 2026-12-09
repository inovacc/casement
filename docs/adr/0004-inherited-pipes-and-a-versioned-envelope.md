# ADR 0004: inherited pipes and a versioned JSON envelope

* **Date:** 2026-11-21
* **Status:** proposed, with `docs/designs/platform-architecture.md` (draft 2). It replaces the first text of this
  number, "private named pipes" (commit 2f2fa6e)
* **Source:** the operator's directive of 2026-11-21 (`docs/designs/platform-architecture/directive.md`)

## Context

The directive (D-11) asks for a versioned protocol on a local transport that is authenticated and not exposed to a
network. Draft 1 took a named pipe per runtime, which needed a random name, an access list, a one-time token and a
check of process ids on both sides, and still left a moment in which another process could connect first.

## Decision

The runtime's standard input and output are two anonymous pipes the shell creates and only that child inherits. Frames
are a 4-byte little-endian length and one JSON envelope carrying a protocol version. The shell holds the child blocked
on its input until the job object is assigned, then sends `hello`. Flow is bounded by a count of requests in flight;
credit per stream is reserved for the first streamed read.

## Consequences

There is no name and no port, so the channel is the identity of the peer: only the process the shell started holds the
other ends. One thread per direction replaces overlapped input and output. A runtime cannot write diagnostics to its
standard output; it uses standard error, which the shell writes to a log file per domain. A process running as the
same user remains outside what a local channel can stop.
