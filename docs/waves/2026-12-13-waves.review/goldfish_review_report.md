# Resolve report: Stage 5, then Codex

Each reader's claim about the code was first read at the line it cites. All of them hold:
- `tabs.rs:327-328` uses `app.state::<Tabs>()`.
- `Cargo.toml:22` sets `panic = "abort"`.
- `knowledge.rs` has no `progress::step` (count 0).
- `progress.rs:8` emits `command-step`.
- `google_command.rs:212-219` is `live_gmail_with_text`.
- `lib.rs:459` and `lib.rs:463` are the before-Builder precedents.
- `docs/BUGS.md:313` states the row's own acceptance.

The operator's standing rule (*Only destructive questions*) answers the approval gate: every PROPOSE FIX is applied.

| Finding | Class | What was done |
|---|---|---|
| ZO-1 | PROPOSE FIX | 2.1 carries the guard: `busy_lines` uses `try_state::<Tabs>()`. Its test: `/agent status` before `Tabs` is managed answers without a panic |
| ZO-2, IC-2 | PROPOSE FIX | 2.1 moves the `--lumi` branch above the `Ready` check and reuses `Pending` and `agent_waiting`; a second proof covers the starting race |
| ZO-3, IC-8 | PROPOSE FIX | 2.4 (was 2.3) seams at `progress.rs:8` and `agent_lumi.rs:66`. Adding a step per conversation to `/kb sync chat` is a derived acceptance part |
| ZO-4, IC-12 | PROPOSE FIX | `B-agent-reply-never-written` moves to 3.2. Its proof is `/tab url`, a panel line, 30 s after a start that keeps the at-start schedule row |
| ZO-5, IC-9 | PROPOSE FIX | 3.3 runs the release executable itself with `/tab url` |
| ZO-6, IC-6 | PROPOSE FIX | `B-google-cliente-waits-silently-on-a-file-dialog` is its own item (2.2), with the row's acceptance: a line from the channel is refused with the sentence instead of waiting |
| ZO-6, IC-7 | PROPOSE FIX | 2.3 is a Rust-side `/agent cancel <n>` in `deliver` plus a Rust time limit. Both use the `lost` flag and the notice "stopped waiting; the command may still be running". The limit's value is decision 4 |
| ZO-7, ZO-8, IC-1 | PROPOSE FIX | Wave 4 is one item: a read by query or by Gmail ids through `live_gmail_with_text`, with a total cap that names each message cut. `B-mail-read-unavailable` is taken there. Nothing raises a limit inside Lumi's turn |
| ZO-9, IC-3, IC-4 | PROPOSE FIX | 2.5 is `agent_lumi::command_line` before the Builder (size, U+FFFD, reply name, exit non-zero). The no-instance refusal is the first statement of setup. Every proof of waves 2 and 3 exports `CASEMENT_DATA` and reads the copy's `agent` folder |
| ZO-10 | PROPOSE FIX | 2.1's no-instance proof runs under `timeout 60` and on the copy |
| ZO-11 | PROPOSE FIX | Each wave's Real data says the installed and portable Casement stay stopped. The first proof step is `/measure`, which names the build |
| ZO-12, IC-10 | PROPOSE FIX | 1.1 and 1.2 carry positive controls; 1.2 also runs for "organizer" |
| ZO-13 | PROPOSE FIX | Wave 3's dependency is stated per item. 3.4 (quotes) is limited to how the task passes its arguments |
| IC-11 | DECLINE | A `--lumi-file` route is new capability (`feat`) inside a `fix` wave (ZO-13). It is left open as `B-agent-line-4096` (c) |
| IC-5 | DECLINE | An explicit start flag is new capability. The two rows are both answered by condition without it: a start with no instance is refused and says so (row 242), and a line arriving while an instance starts is kept and answered (row 344 b). Decision 1 records it |
| ZO-14 | PROPOSE FIX | `B-agent-line-4096` (c) is listed as `part left open` |
| ZO-15 | PROPOSE FIX | The goal names the rows of this run and leaves out the two update rows |
| ZO-16 | PROPOSE FIX | Wave 2's Real data lists the items that write |
| ZO-17, IC-13 | PROPOSE FIX | The cancel proof reads the number from `/agent status` first |
| ZO-18 | PROPOSE FIX | 4.1's proof also reads the turn's step in `/history` |

ESCALATE: none.

## Codex (codex-cli 0.172.0, `codex_plan.md`)

| Finding | Answer |
|---|---|
| PROOF 1.1 | Already in the file. The 1.1 proof expects every `chat` line of `w11b.txt` to read `<sender> · <conversation name>` and none to hold `Open in a pop-up`, `Options` or a presence word |
| PROOF 1.2 | Already in the file. `/kb about when` and `/kb about organizer` query the index, so a match caused by a label shows up as an event whose own text lacks the word. `w12d` is the positive control |
| PROOF 2.1 | Applied. The line is sent 1 s after the start, before the window shows. Before the change, `lib.rs:475` drops it |
| ACCEPTANCE 2.2 | Applied. A read-only Motus run confirms that no file dialog is open |
| ACCEPTANCE 2.3 | Already in the file. The quit path is listed under "Not in this run" as part (c) left open |
| PROOF 2.4 | Applied. The test now requires one step per conversation |
| PROOF 2.5 | Applied. Added proof lines for the U+FFFD refusal and the bad reply name |
| PROOF 3.1 | Applied. The expected list is the one the panel's own `/help` gives |
| PROOF 3.2 | Kept as written. The row's own case depends on timing, so the item is "reproduce, then fix". The expected line is an address in `w32.txt` |
| PROOF 3.3 | Kept as written. A proof-only item is the skill's form for a row the code may already satisfy. The 0.3.9 line is the "today" observation. The release-build command is the proof |
| PROOF 3.4 | Applied. `w34.txt` names `a note.md`, and `/kb list` lists it |
| ACCEPTANCE 4.1 | Applied. The turn's read step carries five distinct Gmail ids, each with its own body. The 30-day request (ii) is the batch case |
| MISSING (count) | Contested. The run table holds 17 distinct rows. `B-start-aborts-before-the-tabs-exist` appears once in it (part b). Its part a sits under "Not in this run" as a part left open and is not counted again. 17 + 0 + 11 + 347 = 375 |
| MISSING (enumeration) | Contested. The skill lets "not reached" rows be cited by where they are held (`git show f2b10a7:docs/BUGS.md`, `docs/BACKLOG.md`). The count is 375 − 17 − 11 = 347 |

Codex's last line: `CLEAN: I checked the Plan criteria against the wave items, cited registers, and their stated reading; the main remaining findings are proof gaps and unreconciled row counts.` No CRITICAL finding.
Disagreements for the operator: the count and the enumeration, both positions above.
