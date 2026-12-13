# Stage 5 (Initial Zoom Out): the readers' findings

Readers: `egm:egm-zoom-out` and `egm:egm-inventive-catalyst`, on opus. Both ran read-only over the whole file, with the brief, the registers, `AGENTS.md`, the project-waves skill and the repository as context. Each finding is summarised in one line. The readers' full answers are in the session's record.

## egm-zoom-out

| Id | Severity | Where | Finding |
|---|---|---|---|
| ZO-1 | CRITICAL | 2.1 | Moving `--lumi` above the `Ready` check lets `/agent status` reach `tabs::busy_lines` → `tabs::with` → `app.state::<Tabs>()` (`tabs.rs:327-328`) before setup manages `Tabs` (`lib.rs:799`). With `panic = "abort"` (`Cargo.toml:22`), that call kills the application. A guard and a test are needed |
| ZO-2 | HIGH | 2.1 | `Pending` (`lib.rs:510`), the line kept when the event fails (`agent_lumi.rs:170-174`) and `agent_waiting` (`src/agent.ts:80`) already exist. Reuse them; no new buffer |
| ZO-3 | HIGH | 2.3 | `knowledge.rs` emits no `progress::step`, so the proof cannot pass. The seam is `progress.rs:8`, not `src/agent.ts:51` |
| ZO-4 | HIGH | 2.4 | `/agent status` is answered in Rust (`agent_lumi.rs:143-156`), so half the proof cannot fail. Use a panel line |
| ZO-5 | HIGH | 3.3 | `/agent status` does not test the panel, and `task lumi:say` runs the debug executable (`Taskfile.yml:50`) |
| ZO-6 | HIGH | 2.2 | No value or scope for the time limit. A limit in JS frees the queue while the command still runs. The row's own acceptance for the dialog was replaced by a derived one |
| ZO-7 | HIGH | 4.2 | "Reads all of them" inside Lumi's turn goes against "Lumi orchestrates, never executes" (`AGENTS.md:38`). The seam may be in `shared/specs` |
| ZO-8 | MEDIUM | wave 4 | `B-mail-read-unavailable` is the 4.1 cause, not the quota |
| ZO-9 | MEDIUM | 2.1, 2.5 | Reply files land under the writer's data root. `CASEMENT_DATA` must be set on every `lumi:say` call. The broken-character and bad-name refusals also exit 0 |
| ZO-10 | MEDIUM | 2.1 | The `Before` needs a time limit (the call never returns), and the no-instance start writes the live data root |
| ZO-11 | MEDIUM | every wave | A running portable takes the second start's arguments. The installed Casement stays stopped, and the first step names the build |
| ZO-12 | MEDIUM | 1.1, 1.2 | The proofs only check that something is absent; they pass with nothing kept. Positive controls are needed |
| ZO-13 | MEDIUM | wave 3 | Three seams, not one cause. The dependency is false for 3.2 and 3.3. The file route is a `feat` |
| ZO-14 | MEDIUM | rows | `B-agent-line-4096` (c), "a long text travels as a file", is neither in an item nor left open |
| ZO-15 | MEDIUM | goal | "Every line" is false by construction: the update rows are not reached |
| ZO-16 | LOW | wave 2 | 2.4 writes but is listed as read-only |
| ZO-17 | LOW | 2.2 | `/agent cancel 1` assumes the line number |
| ZO-18 | LOW | 4.1 | The expected line comes from a model's turn; quote the trace too |

## egm-inventive-catalyst

| Id | Severity | Where | Finding |
|---|---|---|---|
| IC-1 | HIGH | wave 4 | `live_gmail_with_text` (`google_command.rs:212-219`) already reads every message of a query with its text and the count left out. One read by query or by Gmail ids answers 4.1, 4.2 and `B-mail-read-unavailable` without raising a quota inside Lumi's turn. Use the Gmail id, not an index (the search cache lives 15 s, `mail_lumi.rs:600-606`). It needs a total cap that names each message cut |
| IC-2 | HIGH | 2.1 | The fix is moving `lib.rs:478-484` above `475`. The starting race needs its own proof |
| IC-3 | HIGH | 2.1, 2.5 | Refusing at `lib.rs:861-871` runs the scheduler and the indexer first. Instead, one check before the Builder, `agent_lumi::command_line`, beside `credential::command_line` (`lib.rs:459`), for size, U+FFFD and the reply name. The no-instance refusal is the first statement of setup. Bad names are refused silently today (`agent_lumi.rs:134-135`) |
| IC-4 | MEDIUM | wave 2 | Export `CASEMENT_DATA` in the shell that calls `lumi:say`, and read the copy's `agent` folder |
| IC-5 | MEDIUM | 2.1 | Rows 242 and 344 pull against each other. Proposed: separation by condition, with an explicit start flag |
| IC-6 | HIGH | 2.2 | The row states its acceptance: refuse from the channel with the sentence. A timeout does not close the dialog |
| IC-7 | HIGH | 2.2 | A JS limit cannot stop `command.run`, and a late answer is dropped (`agent_lumi.rs:225-227`). A cancel sent through the queue waits behind the stuck line. Answer `/agent cancel` in `deliver` and run a Rust ticker; both use the `lost` flag, with the notice "stopped waiting; the command may still be running" |
| IC-8 | MEDIUM | 2.3 | `progress::step` stores the last step per command, and `status_text` appends it. No change to `agent.ts` |
| IC-9 | HIGH | 3.3 | Run the release executable itself with `/tab url` |
| IC-10 | MEDIUM | wave 1 | The proofs pass at zero items. 1.2 must also cover "organizer" |
| IC-11 | MEDIUM | 3.2, 2.5 | `--lumi-file <path>` answers the quotes and lets a long line run |
| IC-12 | LOW | 2.4 | Send a panel line 30 s after a start that keeps the at-start schedule row |
| IC-13 | LOW | 2.2 | Read the line number from `/agent status` |
