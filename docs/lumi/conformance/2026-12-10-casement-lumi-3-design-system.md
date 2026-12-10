# Casement, Lumi: distance to the proposed Lumi 3.0 design system

<!-- As-built record. Read 2026-12-10 by the casement session (Claude; the evidence was gathered by a read-only agent of
the same model and its main values were checked again by search; Codex did not read it) at casement commit c20309c
(branch main), with the specification submodule `shared/specs` pinned at 30bafa6. Measured against the specification
commit 78dae20 (inovacc-shared/specs, branch docs/lumi-3, pull request 67), chapter
`lumi/spec/32-design-system-3-proposed.md` rev 002 and its cases `lumi/spec/conformance/32-design-system-3.md`. Not
edited in place after this date; a later reading is a new file. A reading is never a verdict. -->

## Notice

The chapter read here is **PROPOSED**. Its own header says: nothing in it binds a host, `13` binds in full, no item
carries an `R-` id, and none counts toward a level. So no status below is a failure of this host against a rule in
force. This file says how far the host is from the chapter **if** the operator decides it, so that the size of the work
is known before that decision. Fourteen questions (Q-32.1 to Q-32.14) are open in that tree; where a status depends on
one, the row names it.

Nothing was run for this reading. No screen was measured, no contrast was computed, no case was walked.

## What draws Lumi in this host

- The panel is the specification's own library, package `lumi` 0.1.0, taken from the submodule:
  `package.json` (`"lumi": "file:./shared/specs/lumi/core/web/lumi"`), stylesheets imported at `src/lumi.tsx:5-6`.
- The submodule is at `30bafa6`, which is behind the specification's `main` (`docs/BACKLOG.md` B-68).
- The host places the panel as a native child view: `src-tauri/src/lib.rs:115-121` (tab strip 36, bar 40, panel 416,
  edge tab 28 by 120).
- The host's own choices are in `src/lumi.tsx:127` (`capabilities: { stop: false, capture: false, voice: false }`) and
  `src/lumi.tsx:881` (`locale="en"`, the context text, the tool labels).

**Most of the distance below is the library's, not this host's.** Under the chapter, a 3.0 panel is the specification's
work; the host's own work is the frame of section 9 (the workspace), what it varies (section 10), and what it turns
off or prints itself.

## Whose distance it is

| Part | Owner if the chapter is decided | Size |
|---|---|---|
| Tokens, type, radii, motion, components of the conversation, references, activity, suggestions, voice | the specification's panel library | a new library; this host takes it by moving its pin |
| The three workspace modes, the header, the reading column, the inspector, splitters, breakpoints | this host (its window and child views) with the library | the largest change in this host: today one fixed layout |
| Cancel, capture and voice turned off | this host | three capabilities to build or keep off with their reason shown |
| Raw codes, JSON and error text printed by host commands | this host | a sweep of `src/lumi.tsx` |
| Literal colours, a gradient and shadows in the host's own surfaces (tabs, home) | this host | small |

## The readings, by label

Status vocabulary: READ, DEVIATES, PARTIAL, NOT IMPLEMENTED, UNVERIFIED, n/a. Paths are relative to the repository
root; `…/web` stands for `shared/specs/lumi/core/web`. Citations marked ✓ were checked again by search at c20309c; the
others are as the reading agent returned them.

### Foundations

| Label | What the host does | Evidence | Status |
|---|---|---|---|
| FND-001 tokens | Semantic `--lumi-*` properties, no literal colour in the panel. Accent `#3484f4` in both themes (the chapter: `#5145CD` light, `#B0A8FF` dark). Token names and palette are the library's. A System / Light / Dark choice exists and persists. No gradient or shadow on messages. The host's own surfaces carry literals, one radial gradient and box shadows | `…/web/tokens/src/tokens.scss:27` ✓; `src/theme.ts:46-54`; `src-tauri/src/theme.rs:3-4`; `src/tabs.css:14,18`; `src/dial.css` | DEVIATES (palette and names; Q-32.4, Q-32.6). The theme choice: READ |
| FND-002 type | `Inter, "Segoe UI", system-ui, sans-serif`. Body 13.5 px on 20 px, in px (the chapter: 15 on 24, in rem). Weights 600 and 700 only | `…/web/panel/src/panel.scss:4` ✓, `:21` ✓ | DEVIATES |
| FND-003 space, radius | Bubble radius 8, controls 4, composer 4 (the chapter: 16, 8, 12). No reading column: the panel is 416 px wide. Gap between messages 8 (the chapter: 24). Focus offset 1 px (the chapter: 2) | `panel.scss:48` ✓ (bubble), `:40` ✓ (gap), `:33` ✓ (focus), `:106` ✓ (composer); `tokens.scss:123` ✓ (control radius); `src-tauri/src/lib.rs:117` ✓ | DEVIATES |
| FND-004 icons, targets | 16 px icons of mixed stroke (1.5 px where stroked), no 20 or 24 px sizes. Icon buttons 32 × 32. Text buttons (Send, Stop, New conversation) 24 px tall | `panel.scss:25` ✓ (text buttons, 24 px), `:30` ✓ (icon buttons, 32 × 32); `…/web/panel/src/icons.tsx:8` ✓ (16 × 16 base); the strokes of each icon were not listed one by one | PARTIAL |
| FND-005 motion | Only the waiting dots (1200 ms, 200 ms apart, with a vertical move) and the busy pulse of the edge tab. No duration or curve tokens. Under reduced motion the dots stand still; no status text replaces them | `panel.scss:80-86,116-119`; `src/styles.css:19-21` | PARTIAL |
| FND-006 accessibility | Panel is a named `complementary` region; the message list is `aria-live="polite"`, not a log; controls are named; a 2 px focus ring. No contrast test found | `…/web/panel/src/LumiPanel.tsx:638` ✓ (the region), `:717` ✓ (the list); `panel.scss:33` ✓ | PARTIAL; contrast UNVERIFIED |
| FND-007 source marks | No source rows exist, so no mark beside one. The panel never names a model. Site names and icons appear on the host's tabs and home tiles, which are not sources of an answer | `src/tabs.ts:93-104`; `src/lumi.tsx:116-124` | n/a today (no sources); Q-32.5 |

### Components and safety

| Label | What the host does | Evidence | Status |
|---|---|---|---|
| CMP-001 keyboard | Escape collapses the panel; the command list is a list box with arrows, Tab, Enter, Escape. Focus is not returned to what opened the panel | `LumiPanel.tsx:588` ✓, `:594` ✓ | PARTIAL |
| CMP-002 states | Empty hint and quick questions; history loading text; a running lane; an error callout with a `code:` line. Disabled Send gives no reason. No skeleton, no age label on kept content | `LumiPanel.tsx`; `panel.scss:89-91` | PARTIAL |
| CMP-003 safety | Answer Markdown is parsed into elements, never as HTML; links are drawn as text and do not navigate. But codes, JSON and raw error text reach the screen: the failure code line, `JSON.stringify(result)` in two host commands, `String(error)` in many. No "Technical details" disclosure | `…/web/panel/src/Markdown.tsx:1-5,21`; `src/lumi.tsx:166-232` | DEVIATES (the host's part) |
| CMP-004 who asserts a state | No reference, suggestion or card state exists to assert | n/a | NOT IMPLEMENTED |

### The conversation

| Label | What the host does | Evidence | Status |
|---|---|---|---|
| CON-002 layout | The person's message is right, in a blue information fill with a border. Lumi's answer is a card with a fill and a border (the chapter: no bubble, no border) | `panel.scss:49` ✓, `:50` ✓ | DEVIATES |
| CON-003 sending | The message is appended at once; the lane says "Sending for N s". No "Sent" on acknowledgement. Stop exists in the library and is turned off by this host | `src/lumi.tsx:127` ✓ | PARTIAL; cancel is turned off in this host (the library has the control) |
| CON-004 scrolling | The view scrolls to the end on every change. No 80 px rule, no "Go to the latest" | `LumiPanel.tsx:305` ✓ | DEVIATES |
| CON-006 send control | A text button 24 px tall. Disabled when the draft is blank, with no reason. Stop is in the lane, not in its place. Enter sends, Shift+Enter breaks the line. **No guard for an input method composing**: `isComposing` appears nowhere in `src` or the panel's source | `LumiPanel.tsx:594` ✓; search for `isComposing`: 0 matches ✓ | DEVIATES |
| CON-013 composer | Grows from about 51 px to 128 px. No compact and expanded forms | `panel.scss:106` | DEVIATES |
| CON-014 attachments | None. The capture button is disabled and does nothing | `src/lumi.tsx:127` ✓ | NOT IMPLEMENTED |
| CON-015 context | One fixed text, "Browser: the open page", not removable, no source or account | `src/lumi.tsx:881` ✓ | PARTIAL |
| CON-016 message actions | No copy, feedback or regenerate | `LumiPanel.tsx` | NOT IMPLEMENTED (feedback and regenerate wait for Q-32.12) |
| CON-018 mention picker | None; the slash-command list is a different thing | `LumiPanel.tsx:588` ✓ | NOT IMPLEMENTED |

### Voice, suggestions, references

| Label | What the host does | Evidence | Status |
|---|---|---|---|
| VOZ-001 to 003 | A microphone button that is disabled; this host sets `voice: false` | `src/lumi.tsx:127` ✓ | NOT IMPLEMENTED |
| SUG-001, SUG-002 | No suggestion after an answer. Six quick questions show only while the conversation is empty. The chapter's section 6 says it has no starter questions, and Q-32.13 (suggestions against chapter `26`: count, the mutation kind, starter questions) has the default "SUG as written", that is, no starter questions | `src/quick.ts:3-25` (the quick questions); the chapter, section 6 and Q-32.13 | NOT IMPLEMENTED |
| REF-001 to 006 | No citation, preview, source list, inspector or reference fields. A Markdown link is drawn as plain text | `Markdown.tsx:21` | NOT IMPLEMENTED |

### Activity

| Label | What the host does | Evidence | Status |
|---|---|---|---|
| ACT-001 | A lane with three dots, "Sending for N s" and steps from the progress events (thinking, tool start, tool done, by tool id; the host supplies the labels). No "No news for 10 s", no offer of Stop at 30 s, no terminal wording; the lane is removed at the end | `…/web/panel/src/activity.ts:41-57`; `src/lumi.tsx:881` ✓ | PARTIAL |
| ACT-002, ACT-003 | No event id or sequence handling; no plan, a flat list of steps. The chapter marks both as needing an engine change (Q-32.1, Q-32.7) | `activity.ts` | NOT IMPLEMENTED |
| ACT-004 | The lane sits at the end of the list, not above its answer; announcements are not limited to one every 2 s | `LumiPanel.tsx:717` ✓ | PARTIAL |
| ACT-005 summary | A finished turn keeps its step chips with a check or a cross. No count of sources, no duration | `LumiPanel.tsx` | PARTIAL |
| ACT-006 approvals | The library draws no card yet. The host draws its own forms in the conversation (a sign-in from the vault, a picker of sources, the PIN), each driven by its own component and a command, not by an action row. The Rust conversation store does hold action rows (`ActionRow` journaled, `actions()`); no confirm path was found in `src-tauri/src` by search | `src/vault-login.tsx:1-30`; `src/action-picker.tsx`; `src/lock-form.tsx`; `src-tauri/src/conversations.rs:17` ✓, `:32` ✓, `:182` ✓ | NOT IMPLEMENTED as the chapter's card; the row is stored, the confirm path NOT FOUND |

### The workspace

| Label | What the host does | Evidence | Status |
|---|---|---|---|
| WSP-001 modes | One layout: the page on the left, Lumi in a 416 px column on the right, under a 36 px tab strip. No traditional, copilot or expanded mode, no mode control | `src-tauri/src/lib.rs:115-121` ✓, `:152` ✓ | NOT IMPLEMENTED |
| WSP-002 parts | Panel header 48 px (the chapter: at least 56). Not resizable, no splitter, no inspector. Whether the panel is open is not remembered across runs | `tokens.scss:134` ✓; `lib.rs:117` ✓ | DEVIATES |
| WSP-003 geometry | Window minimum 960 × 480, default 1440 × 900; the panel is always 416 px. No rail, drawer, overlay or breakpoints | `src-tauri/tauri.conf.json:19-22` ✓ | DEVIATES |
| WSP-004 collapse | The composer's limit is 128 px, not 40 % of the useful height | `panel.scss:106` | DEVIATES |
| WSP-005 over the host's screens | The panel never covers the page: the page view ends where the panel or its edge tab begins. This is what `13` R-13.3 asks today; the chapter's overlays are undecided (Q-32.3) | `lib.rs:152` ✓ | READ against `13` |
| WSP-006 Lumi closed | An edge tab 28 px wide with the icon and the name; it fills and pulses while a turn works. No count of unseen items on it (the taskbar badge carries the unread total of the applications, a different thing) | `lib.rs:118-121` ✓; `src-tauri/src/badge.rs:1-8` | PARTIAL |
| WSP-007 outside changes | The panel library draws no card: its README leaves "a card" to a later slice. The Rust store returns action rows. A search of `src-tauri/src/*.rs` for a function named `confirm…`, `approve_action` or `decide…` found only pairing, cookie consent and tests, none that confirms an action row. That search does not prove there is no other path | `…/web/panel/README.md:104` ✓; `src-tauri/src/conversations.rs:182` ✓; `src-tauri/src/peers_host.rs:557` ✓, `src-tauri/src/consent.rs:160` ✓ (the only matches) | NOT IMPLEMENTED for the card; the confirm path UNVERIFIED |
| WSP-008, WSP-009 administration | No surface for integrations, accounts and connection states. Accounts are managed by slash commands; the home grid lists applications. The chapter parks this as the host's (Q-32.11) | `src/lumi.tsx`; `src/home.ts` | NOT IMPLEMENTED |
| WSP-010 rich content | Markdown tables only. No mail row, event, conflict, person card or chart | `Markdown.tsx:54-72` | PARTIAL |

### What the host varies, and the purpose

| Label | What the host does | Evidence | Status |
|---|---|---|---|
| VER-001 | Fixed `locale="en"`; the context text; the tool labels. It does not override the accent. Quick questions follow the system language. No density choice | `src/lumi.tsx:881` ✓ | PARTIAL |
| VER-002 | No declaration of a 3.0 version or its capabilities. The capabilities it passes are the present library's three | `src/lumi.tsx:127` ✓; `src-tauri/src/engine.rs:390` | NOT IMPLEMENTED |
| LDS-004 | No demonstration data is shown in the panel. Local notes are marked as the host's, not the AI's | `src/lumi.tsx:101-124` | READ for the notes cited; the rest of the panel and the vault's fixtures UNVERIFIED |

## The five largest distances

1. **The workspace.** One fixed layout with a 416 px column, against three modes with a reading column, an inspector,
   splitters and breakpoints (WSP-001 to WSP-004). This is the host's own work and the largest.
2. **The look.** Accent, palette, type sizes and radii all differ (FND-001 to FND-003). It arrives with a 3.0 library;
   the host's part is its own tab and home surfaces.
3. **Sources.** No reference, citation, source list or suggestion exists (REF, SUG, CON-015, ACT-005's count). The
   chapter says most of it needs the engine to give reference metadata (Q-32.2).
4. **Conversation mechanics.** Scrolling always follows; Enter sends while an input method composes; the send control
   is a 24 px text button with Stop elsewhere; cancel, capture and voice are off in this host (CON-003, CON-004,
   CON-006, VOZ).
5. **What reaches the screen.** Codes, JSON and raw error text printed by the host's commands (CMP-003).

Two of these do not wait for the chapter, because `13` or plain correctness already covers them, and each is a row in
`docs/BUGS.md` with this file's date: the missing guard for an input method composing (CON-006), and the raw JSON and
error text on screen (CMP-003).

## Not determined

- Where an action row is confirmed (ACT-006, WSP-007): the row is stored, and no confirm path was found. The reading of
  2026-11-25 in this folder is the place that looked at authorization; it was not read again here.
- Every contrast ratio, and everything about how the panel looks on screen: no capture was read.
- How far the pinned `30bafa6` is behind the tree the chapter calls the version before 3.0 (`e2eed7b` plus its open
  pull requests), and whether the panel work that exists only in the specification's base checkout changes any row
  above.
- Whether the vault's fixtures can be shown to a person (LDS-004).
- The citations not marked ✓.

## What this reading needs next

The chapter's commit may change while its questions are answered. When a section of it is decided and carries `R-32.n`
ids, a new reading is written against that commit, with the cases walked.
