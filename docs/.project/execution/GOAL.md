# Release goal: one context from every source
<!-- rev:003 (RFC 3339) 2026-12-12T01:39:26Z -->

Set by the operator on 2026-12-10: *"Ese va a ser el goal de nuestra próxima release. Ella no puede salir sin esas cosas."* His list: *"creación de base de conocimientos a partir de actas, transcripciones y videos de reuniones … comunicación con Sonnet para contextos de aplicaciones … que él pueda buscar en Jira, Confluence, Gmail, Google Calendar, Google Chat y crear un contexto enorme con eso, y se pueda comunicar con Robo [Rovo]."*

## Goal

The person, in the application, asks one question about any topic and gets one context assembled from meeting files, Gmail, Google Calendar, Google Chat, Jira and Confluence, each piece naming its source, and can hand that question and context to Rovo and to Claude Sonnet and read their answers in Lumi's panel.

**Not met when** any of those sources is absent from the answer to a topic it holds, the answer does not say which sources it left out or cut, or Rovo or Sonnet cannot be asked from the panel.

Out of scope for this release: sign-in recording per application, the script executor, the single message contract, Drive, GitHub.

"Sonnet" is read as the Claude Sonnet model (the operator has not confirmed it).

## Ladder

| # | Feature | Done-signal | Already built? |
|---|---|---|---|
| 1 | Minutes and transcripts into the knowledge base | `/kb add file <path>` keeps a `.txt`, `.md`, `.vtt` or `.srt` and `/kb about` answers from it with the file named | in progress (pull request 18) |
| 2 | Local meeting video or audio into the knowledge base | `/kb video <local file>` ends with a transcript item that `/kb about` answers from | part: `src-tauri/src/video_kb.rs:267` accepts only a YouTube address |
| 3 | Google Chat into the knowledge base | `/kb sync chat` keeps the spaces' messages and `/kb about @chat` answers | none: no reader and no scope (`src-tauri/src/action.rs:12`) |
| 4 | Jira searched live | a search returns issues of the signed-in site with key and title, and they enter `/kb about` | part: `src-tauri/src/jira_record.rs:201` reads one issue through the tab; `jira_import.rs:208` reads a folder |
| 5 | Confluence searched | a search or sync returns pages with space and title, and they enter `/kb about` | none |
| 6 | One hand-off of question and context, and Rovo's conversation inside Lumi | a question typed in Lumi's panel reaches Rovo and its answer is shown there with its sources | part: `src-tauri/src/jira_rovo.rs:1` installs, enables and opens the extension; it asks nothing |
| 7 | Claude Sonnet reachable from Lumi | a command sends the assembled context and a question to the model and shows the answer; the key lives in the vault | none; the transport for Lumi's platform model exists (`src-tauri/src/https.rs:1`, `engine.rs:4`) |
| 8 | **One question, every source — the goal is met here** | one `/kb about <topic>` answers from meeting, mail, calendar, chat, Jira and Confluence items, grouped by source with counts, and names every source it left out or cut | part: pages, mail and calendar (`src-tauri/src/knowledge.rs:672`); 20 mail hits and 20 items at most (`knowledge.rs:32`) |
| 9 | Optional after the goal: knowledge jobs run by a background agent, their state in the main panel (`docs/BACKLOG.md` B-103) | | |

Cut as already built: Gmail and Google Calendar in `/kb about` (`knowledge.rs:643`, `knowledge.rs:672`).

Order: 1 to 5 are independent of each other; 6 and 7 share the hand-off of question and context, defined once in 6; 8 is last.

## Codex's attack (2026-12-10, read-only, on `main` at `3c239c1`)

Verdict: **needs changes**, taken into the table above:

- Mail in `/kb about` is answered from the local mail store, not from a live call; the calendar is a sync that is asked later. The 360 answer says how fresh each source is.
- The done-signal of rung 8 needed a definition of "every source that holds the topic": the answer names the sources left out and the cuts (the caps of 20).
- Rungs 6 and 7 need one shared hand-off of question and context.
- No Atlassian client and no Anthropic route exist in the code; `/consult` and `/chatgpt` drive ChatGPT's page and do not count toward rung 7.

Codex ran nothing: no rung's signal has been observed.

## What only the operator can give

- Rungs 4, 5 and 6: an Atlassian site that may be opened on this machine (the client's opens only on the company machine).
- Rung 3: a new Google consent with the Chat scopes.
- Rung 7: the route to the model and its key.

## State of the ladder on 2026-12-11

Code merged, per pull request; a merged pull request is a fact, not a verdict, and the operator alone closes a rung.

| # | State |
|---|---|
| 1 | merged: PR 18 (minutes, transcripts), PR 25 (Word minutes); seen on a real Gemini notes file |
| 2 | merged: PR 23 (local recording); blocked outside: the platform answers 403 `capability_not_enabled` to the upload (`docs/BUGS.md` B-kb-capability-not-enabled) |
| 3 | open: the current goal below |
| 4 | part: PR 24 (`/kb sync jira`, the signed-in site) |
| 5 | open: the current goal below |
| 6, 7, 8 | open |

## Current goal (operator, 2026-12-11): Confluence and Google Chat in the knowledge base

His words: *"crea un plan para poder hacer esa integración Confluence, Google Chat, y marca un goal que sería ese trabajo."* Rungs 5 and 3 of the ladder above.

**Goal.** The operator, in Casement, asks `/kb about <words>` and gets answers from the Confluence pages and the Google Chat messages of the accounts signed in inside Casement, which he cannot do today.

**Observation that proves it.** After `/kb sync confluence` and `/kb sync chat`, `/kb about <a word that occurs in one known page> @confluence` and `/kb about <a word of one known message> @chat` each return that item with its link, and the same question with no source returns both beside the mail, calendar, Jira and meeting items.

**Not met when** either source returns nothing for a word that is on screen in the signed-in page, or an item has no link back to its page or message.

Out of scope: writing to Confluence or Chat, attachments, Rovo, Sonnet.

| # | Feature | Done-signal | Already built? |
|---|---|---|---|
| C0 | The accounts are signed in inside Casement | `/tab run @jira` and `/tab run @google-chat` each answer that the page is the signed-in application (a boolean and the host), and one known page and one known message are named for the proof | the apps exist (`apps.rs:294`, `apps.rs:322`); sign-in is a state of this machine |
| C1 | Confluence reachable from the signed-in Atlassian tab | in the live page, a bounded content search answers 200 with a count; the fields a page carries (id, title, space, body, version date, link) and the size of one answer are written down in the pull request | none; the pattern is the Jira sync's `fetch` in the page (`knowledge.rs:843`, `knowledge.rs:956`) |
| C2 | `/kb sync confluence [days-back]` | pages changed in the window are kept as items of source `confluence` (title, space, plain text of the body, link, updated), bounded by a ceiling and said when cut; a second run adds none and updates only what changed | none (`knowledge.rs:1083`: only jira and calendar) |
| C3 | `/kb about … @confluence`, `/kb list @confluence` | the known page's word returns that page with its link | the source filter exists (`knowledge.rs:355`) |
| H1 | Google Chat's route chosen from a live probe | in the signed-in Google Chat tab, what the page gives for spaces and messages (rows and its own requests) is read and written down, and whether Google's Chat API is usable for this account with the person's own consent; the route with its evidence is recorded | none; `shared/google` asks no Chat scope |
| H2 | `/kb sync chat [days-back]` | messages of the window are kept as items of source `chat` (space, sender, time, text, link), bounded and said when cut; a second run adds none | none |
| H3 | `/kb about … @chat` — **the goal is met here, with C3** | the observation above, on real data | the source filter exists |
| O1 | Optional: both syncs as scheduled jobs, their state in `schedule.log` | | the allowed list holds one job (`schedule.rs:26`) |

Order: C0 first; C1 to C3 and H1 to H3 are two independent lines; each web step is proven in the live page before its code (the 2026-11-26 rule).

Rules of the work: a reply written to the agent channel carries counts, titles and links of chat items, not message bodies (`docs/BUGS.md` B-agent-reply-carries-one-time-codes); each sync holds its tab (`tabs::take_page`); the size of one page answer is measured in C1 and H1 before a page size is chosen.

### Codex's attack (2026-12-11, read-only, on `main` at `fd0c341`)

Nothing of C1, C2, H1 or H2 is built: the sync dispatch holds only Jira and calendar (`knowledge.rs:1083`). The source filter of C3 and H3 exists and needs only items with the source. Every done-signal is observable with `/tab run` and the agent channel. Taken into the table: the sign-in state and the known page and message (C0), the measured size of a page answer, and the boundary for chat text in agent replies. Unproven until run: every live probe and the observation on real data.

### State of the current goal on 2026-12-12

| # | State |
|---|---|
| C0 | Google Chat signed in inside Casement: seen. Atlassian signed in, but its only site has no Confluence |
| C1, C2, C3 | blocked: `docs/BUGS.md` B-confluence-absent-on-the-signed-in-site. Needs a site with Confluence signed in inside Casement |
| H1, H2, H3 | merged: PR 50 (`/kb sync chat`); seen on the account's real conversations (1 message kept, second run none added, `/kb about <word> @chat` returns it with its link, and beside mail with no source). Not seen: a space, a conversation longer than its page draws |
| O1 | open |

The goal is half met: the chat half was observed; the Confluence half waits on an account that has it.
