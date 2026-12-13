# Concepts brief: the waves of 2026-12-13

Written from steps 1 and 2 of `/project:waves:generate`, without EGM's interview (the command's step 3.2).

## What was read

- `docs/BUGS.md` at f2b10a7: 250 rows. 31 are read as not open (closed, fixed and observed, outside Casement, parked), so 219 are open.
- `docs/BACKLOG.md`: 182 rows over four tables, 155 open.
- GitHub: no open issue, no Dependabot alert.
- `docs/ROADMAP.md`: none exists.
- The product path was run once on the published 0.3.9 portable through the agent channel: `/platform`, `/agent status`, `/app gmail`, `/tab url`, a question on the open page, and `/kb list`. Everything answered. `/kb list` showed one live defect: a Google Chat item's title holds the list row's presence word and button labels. It is filed in this branch as `B-kb-chat-title-carries-the-list-row-controls`.

## Causes found

1. **The knowledge base keeps a source's own labels as content.**
   - Chat titles carry the row's controls (`knowledge.rs:1043`).
   - Calendar bodies carry "When:" and "Organizer:", which the index matches (`knowledge.rs:688-700`).
   - Both are the knowledge base saying something the source did not say. The first is the live defect, so this wave goes first.
2. **A line handed to the agent channel is not always answered.** This is the cause with the most rows (about fifteen). Every session that drives Casement meets it.
   - Seams:
     - `lib.rs:475` drops a line that arrives while the first instance is starting.
     - The first start handles `refine` and `--open` but not `--lumi` (`lib.rs:861-871`).
     - The panel runs lines one after another with no time limit (`src/agent.ts:39-46`).
     - The size refusal is written to the reply file but the caller's exit is 0 (`agent_lumi.rs:123-133`).
   - PR 41 already moved the queue to the Rust side. Several rows may be satisfied and get proof-only items.
   - The cause is split into two waves (at most five items each), the second after the first because both change `agent_lumi.rs` and `src/agent.ts`.
3. **Lumi's mail read selects a message by day, sender and subject** (`mail_lumi.rs:636-643`, `684-695`). Same-day twins cannot be read, and a per-turn limit nobody named cut a 24-message read at 19. Both were seen 2026-12-12.

## Why these four, and what was left out

- Live defects come first (class 1). The open BUGS rows come next (class 2), the cause with more rows first. Within the four waves no backlog demand (class 4) was reached.
- Left out with a reason: the rows waiting on the Platform, on an Atlassian site with Confluence or Rovo, or on the operator's word.
- Not reached: the remaining open rows, among them the tab and new-window family (about six rows), the flaky vault test family (five rows), Rovo, Instagram state in files, and the unread and notification rows.
- `B-update-install-no-agent-reply` and `B-update-install-leaves-no-answer` belong to cause 2, but no proof can run from a wave's own build: it would need a published release newer than the build under test. They are counted as not reached.

## Trade-offs

- **Proofs that write** (a knowledge sync, a file added to the knowledge base) run on a copy of `database.sqlite` under `CASEMENT_DATA`. The pages' signed-in profiles live in the application's data folder, not the data root, so the copy keeps them signed in.
- **Rows whose cause is not known** get "reproduce, then fix": the read quota (`B-lumi-mail-read-stops-at-a-read-quota`) and the never-written reply (`B-agent-reply-never-written`).
