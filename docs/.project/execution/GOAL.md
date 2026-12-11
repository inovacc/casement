# Release goal: one context from every source
<!-- rev:001 (RFC 3339) 2026-12-10T21:19:58Z -->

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
