# Goldfish readings of the brief: the agenda agent and the audit history

2026-11-21. Three read-only reviewers with no history of the brief (`egm-zoom-out`, `egm-design`,
`egm-codebase-details`), mode BRAINSTORM, read against the host at 57c75d1, the Lumi specification at 096430d, the earlier job-search
application and the earlier browser application. Deduplicated; each line names what the design (`../agenda-agent-and-audit.md`) did with it.

| # | Finding | Lenses | Resolution in the design |
|---|---|---|---|
| 1 | The library's team is a router over hand-written agents; an agent gets no model, tools or recorder; its sink cannot refuse a call (`team/src/agent.rs:61-111`, `orchestrator.rs:89-124`) | all three | The agent is the named owner of tools in Lumi's one engine; a looped agent is a non-goal and a recorded distance |
| 2 | `StepStart` is `{tool, label, kind}`: no episode, agent or object (`host/src/presence.rs:50-59`) | design, codebase | Table "Where each member comes from" |
| 3 | The journal is the wrong donor: best-effort, append-only, refuses nothing (`journal.rs:380-426`); the mechanism is `episodes.rs` and `host_steps.rs` | all three | Store ported from those two; journal not brought |
| 4 | "One entry feeds the live line and History" is false: progress, team events and the recorder are three streams; R-22.59 keeps progress as the live input | zoom-out, design | Section "What is drawn, and from what" |
| 5 | The entry was not the specification's step: closed kinds, `basis`, `direction`, counts beside the step, R-22.55 | design, codebase | Step and episode in the specification's shapes; host record beside the step |
| 6 | First-start operations cannot be presence episodes without an approved declaration (R-22.52, R-19.103) | design | Non-goal; Q2; slice A2 waits |
| 7 | Closing an interrupted step at restart time invents a period (R-22.24) | design | End time left empty |
| 8 | A shared SQLite file with a 5 s timeout stalls `begin`; `seq` is per episode | design | Own file, 250 ms, one connection |
| 9 | Scopes: Drive reads need `drive.readonly`; the client JSON and the 7-day testing limit were left out | all three | Section "The Google connector"; Q5 |
| 10 | The transferred Google entries land in a group of their own; `Vault::get` reads only `sites` | zoom-out, codebase | A3 adds a read by group; Q4 |
| 11 | "The earlier browser application's copy, the larger one" is wrong (4 042 lines against 4 762); best base is its reads and the earlier job-search application's write | codebase | Corrected |
| 12 | No card path or gate in Casement; A5 is ST-44 | zoom-out, codebase | Section "The card" |
| 13 | A History tab is a separate surface (R-22.8) | design | `/history` from the panel |
| 14 | The alias pool must be persisted | design, codebase | Stored in `history.sqlite` |
| 15 | A1 too large; durable conversation records are ST-06 | zoom-out | A1 cut to store, recorder, interrupted rule, `/history` |
| 16 | A looped agent doubles model requests and stores a function response | design | Avoided by resolution 1 |
| 17 | Refused calls and `thinking` have no step | design, codebase | G1 reworded; as-built reading |
| 18 | Platform lists hold other Google crates (the messaging shell, gogcli, a credential service), none shared | codebase | Named, not used |
| 19 | Port cost: `rusqlite`, edition 2024 let-chains, the earlier job-search application's guard and profile model | codebase | Ported parts named; the rest rewritten |
| 20 | A path crate instead of a shared repository | zoom-out | Not taken: the platform rule; slice A3a |
