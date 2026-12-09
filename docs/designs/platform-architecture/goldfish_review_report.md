# Goldfish readings of draft 1: the platform architecture

2026-11-21. Three read-only reviewers with no history of the draft (`egm-design`, `egm-zoom-out`,
`egm-implementation-readiness`), all on Fable, read draft 1 (commit 2f2fa6e) against the directive, the umbrella, the
agenda design and the code at 06f8f03. All three returned "not ready". Deduplicated; each line names what draft 2 did.

| # | Finding | Lenses | Resolution in draft 2 |
|---|---|---|---|
| 1 | One executable contradicts the dependency rules and "a runtime links no SQLite" | all three | Two executables (ADR 0001); rules by package name on the closure |
| 2 | "The step is written before the call leaves" does not cover an agent loop or a host job in a runtime | design | The correlation rule of "Lumi"; no model loop in a runtime (ADR 0005) |
| 3 | Two roadmaps alive; DL-2, DL-3, ST-50 to ST-53, the page host and the card path had no slice | design, zoom-out | Table "Every earlier id"; slices P5a to P5e |
| 4 | Nothing the owner uses before P7; five infrastructure slices and five specifications first | zoom-out | `jobs` at P3a; specifications reduced to the three that decide visible behaviour |
| 5 | P1 is several slices; P2 and P3 too | all three | P1a to P1c, P2a to P2d, P3a and P3b |
| 6 | The exact shapes of P1 were deferred to unwritten specifications | readiness | Envelope, kinds, hello order, error codes and transition table written in the design |
| 7 | The workspace conversion breaks on nested workspace roots, the release profile, the lock file | design, readiness | "Cargo workspace": exclude, profile and lock moved |
| 8 | Statements in a "types only" contract; the sender names its own context | design | Store crates; the broker takes the domain from the pipe |
| 9 | Transactions, idempotency, audit, migrations and long reads were one clause each | design | "Persistence" |
| 10 | No path for files and media | design | The `blob` capability; imports run in the shell |
| 11 | ADR 0002 understated the loss | design | The five losses listed; restart registration and the timer measurement in P2d |
| 12 | Job memory limits do not end a process; a CPU cap causes heartbeat kills; a tab's memory is outside every job | design | ADR 0006; "Supervision and limits" |
| 13 | Spawn and job assignment race; no single instance; orphan sweep undefined | design, readiness | The child blocks on its input until assigned; single instance in P2a; the sweep dropped |
| 14 | The named pipe handshake was weaker than an inherited pair | design, zoom-out | Inherited standard input and output (ADR 0004) |
| 15 | Heartbeat false kills; credit deadlock; no frame size cap | design | Supervisor's own thread, suspend pause, maximum frame, exemptions |
| 16 | The single engine thread and a re-entrant `lumi.tool` | design | A runtime never calls the engine; the queueing rule |
| 17 | Outbound requests moved into runtimes unannounced; a refresh token cannot stay out of a runtime | design | "Security": stated as accepted; long-lived secrets stay in the shell |
| 18 | Continuity: in-doubt acts, lazy start losing unfinished jobs, shutdown order, missed and overlapping schedules | design | "Continuity"; the unfinished-jobs table; schedule rules |
| 19 | Event subscriptions, deadline clock, disconnect, capability scopes, the error list | design, readiness | "IPC, version 1" |
| 20 | The gate is a constant and no card exists, yet both were relied on | design | Rows in "Current state"; G-8; P5c |
| 21 | A manifest per application carrying domain fields | design | An application entry and a domain entry |
| 22 | A 15-field manifest file format and 14 crates on the first day | zoom-out | The registry as Rust types; three shared crates; the rest shell modules |
| 23 | Credit, chunks and negotiation exercised by no slice | zoom-out | Reserved; a bounded in-flight count and equality (Q-P7, the operator's to overrule) |
| 24 | `agenda` is scope the directive did not ask for | zoom-out | Not settled by the session: Q-P2, placed after `jobs` |
| 25 | `/map` writes JSON files and cannot prove the broker | zoom-out, design | Site maps stay shell tooling; the broker is proven on the earlier job-search application's postings |
| 26 | The state diagram contradicted P1's signal | design, readiness | The transition table and holders |
| 27 | Acceptance row 1 was false (WebView2 children); rows 3, 10, 12, 13 named no check | design, readiness | Rewritten with a named test each |
| 28 | Numbers had no source; a debug worker would open a console; diagnostics had no sink | readiness | The configuration file; no console window; standard error to a log |
| 29 | No domain map, no ADR on supervision, "D-2: all sections" | design, zoom-out | Domain map; ADR 0006; D-2 traced by principle |
| 30 | Line references off by two; 138 test attributes against "137 tests" | zoom-out, readiness | References corrected; the count is no longer cited |

Not checked by any reviewer, and still unproven: the Windows behaviours the design rests on (job memory limit
notifications, nested jobs, a hidden webview's timers, inheritance of only the three pipe ends). Slices P1b, P2a and
P2d observe each on the machine.
