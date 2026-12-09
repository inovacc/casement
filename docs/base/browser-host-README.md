# browser-host: an empty browser beside Lumi
<!-- rev:017 (RFC 3339) 2026-12-09T17:39:42Z -->

A Tauri 2 window, opened maximized (1440 x 900 when restored), with the browser on the left and Lumi's panel on the right: the example host that
depends on the library's two entries and nothing else, and runs one real turn (step 8 of
`../../workbench/docs/research/2026-11-18-core-loop-plan.md`; ADR 0021). It shows the fusion of the application and
the assistant: the panel asks, the library's engine runs the turn, and the one tool the host gave Lumi reads the page
the person has open. Frontend: plain TypeScript and React 19 (the panel's own), Vite, pnpm.

## What it does today

- **The browser** (left): a bar (back, forward, reload, an address field) drawn by the main webview, and the page in a
  child webview below it. The page starts empty (`about:blank`). An address typed with Enter opens in the page webview;
  `https://` is added when no scheme is typed; only `http`, `https` and `about:` addresses are opened. There is no tab,
  history list, bookmark, download or password store.
- **The splash** (`src/splash.ts`, `src/splash.scss`, `src-tauri/src/splash.rs`, `src-tauri/capabilities/splash.json`):
  at start a small frameless window (420 by 260, label `splashscreen`) shows the example's mark, its name and "Starting…"
  while the main window, created hidden, loads. The splash shows itself once its mark has loaded (or after 400 ms), so it
  is never an empty box; the bar's page calls the command `app_ready` once its first read of the start page is made, and
  the shell then shows and focuses the main window and closes the splash. If that call never comes, an 8 second timer does
  the same, and it is joined at exit. This follows `tauri/spec/04-startup.md` R-4.1 to R-4.3; the update gate (R-4.4)
  and the start-minimized rule (R-4.7) are not ported, since the example has no updater and no autostart. One bundle
  draws both windows: `src/main.ts` picks the splash or the bar by the window's label. Not run (no window was opened).
- **The start page**: the window opens on a speed dial, a search box and a grid of shortcut tiles, ported from a host
  application's speed dial (`src/dial.ts`, `src/dial.css`, `src-tauri/src/dial.rs`). The page webview carries remote
  content and has no IPC, so the grid is drawn by the main webview, below the bar and left of the panel (the full width
  when Lumi is collapsed); while it is shown the page webview has zero size, and `layout()` in `lib.rs` is still the one
  place that sizes the three webviews. Opening a tile, typing an address or searching navigates the page webview and
  gives it its area back; the home button left of the back button shows the grid again. The list (title and http or
  https address per tile, search engine, grid side from 3 by 3 to 6 by 6) is a JSON file `start-page.json` in the app's
  data directory, loaded at start and written after each change; a write that fails is refused, nothing changes and the
  bar shows why. It starts empty. You can add, edit and remove a tile (removing asks twice), reorder by dragging or with
  Alt and the arrow keys, page through a grid that holds more tiles than N by N, and search with Google, Bing, DuckDuckGo
  or Brave (a typed web address is opened as it is). A tile shows the first letter of its site. Left out: thumbnails and
  icons as images, the dashboard view, stars and proposals by Lumi, removal cards, import and export, and the file
  notices other than "the saved file could not be read".
- **Light and dark** (PROPOSED, `spec/13` section 4.4, R-13.45 to R-13.50; `src-tauri/src/theme.rs`, `src/theme.ts`): the
  person's choice is `system` (the default), `light` or `dark`, kept in `settings.json` in the app's data directory
  (beside `start-page.json`) and read in Rust before any window exists; a stored value the host does not know reads as
  `system` and is not rewritten until the person chooses. `system` follows the operating system live (the shared
  tokens' `prefers-color-scheme`; the frame colour follows on the window's `ThemeChanged`) and is light where none is
  reported. Both windows of `tauri.conf.json` are declared `create: false` and built in `setup` from that declaration, so
  each gets the `surface/panel` colour of the resolved mode as window and webview background before its page loads, and
  an initialization script that sets `data-lumi-theme` on the root before first paint (the panel's webview gets the same
  script); `system` sets no attribute. Two ways to change it: the panel's command `/theme system|light|dark` (alias
  `/tema`; `/theme` alone answers with the current choice, any other argument with the usage; no turn, nothing sent) and
  a button in the bar (never in the panel's header) that cycles system, light, dark with an accessible name that says the
  current value. A change is one event, `theme-changed`, to `main` (bar and start page), `lumi` and
  `splashscreen`; the splash's capability gained `core:event:allow-listen` and `allow-unlisten` for it. No colour
  transition is added, and under `prefers-reduced-motion: reduce` transitions are switched off. **Pages the host did
  not write (R-13.49):** the host never calls `Window::set_theme`, because on Windows the runtime hands the window's
  theme to every webview of it as its colour-scheme preference (`tauri-runtime-wry` 2.11.4, `src/lib.rs` lines
  4292-4301 and 5063), which would change what the page webview reports; so the title bar stays the operating
  system's, the page webview's background is not painted and no style is injected into it. **Deviation, pending
  Q-13.21:** R-13.46 as it stands asks for the presentation-preference card (R-13.19) with the key `theme` declared in
  the host's profile; the panel's host interface has no way to draw an action card (`core/web/panel/src/host.ts`:
  `HostCommand.run` returns a string, line 53, and the file names no card), and this example builds no host registry
  or manifest (`sets_only_profile_keys` is in `core/rust/host/src/registry.rs` line 93 and is not used here), so the
  person's own command and the bar's press apply the change directly, which is the proposal of R-13.46 beyond the rules
  as they stand. No card of the example's own was drawn. The contrast of every text and background pair the example's
  own styles use is checked in both modes by a Rust test that reads `tokens.css`. There is no TypeScript test runner in
  this example (`package.json` has none), so the command's three answers are tested in Rust (`theme.rs`, the parsing
  and the answers) and none was added in TypeScript. Run on 2026-11-21 (machine results): `tsc --noEmit` exit 0; `cargo check -j1` exit 0; `cargo test -j1` exit 0, 91 passed in the library tests, 11 of them in `theme::tests`. Not run: the window (no first-frame capture, no `/theme` typed, no restart with `dark` stored), a real operating-system mode change, and `vite build` of the two pages; the first-paint script, the `create: false` window build and the splash capability are unobserved at runtime.
- **Lumi** (right): the panel from the web entry package `lumi`, mounted with a `PanelHost` whose `send` calls the
  command `lumi_send`. The panel is 416 px wide; collapsed, its webview shrinks to the edge tab and the page reaches the
  window's right edge (`spec/13` R-13.3, C-13.3-2).
- **The turn** (`src-tauri/src/engine.rs`): at start the Rust side assembles one `lumi::turn::Engine` over
  `lumi::records::MemoryStore`, with a catalogue of one read tool, `page_read` (`mutates: false`, `outward: false`,
  impact low, `untrusted: true` because the title is written by the web page; titles in `en` and `pt-BR`). The executor
  returns `{url, title}` read from the page webview: the address through `Webview::url`, the title through
  `Webview::eval_with_callback("document.title", ...)`. `lumi_send` runs one `Engine::send`; the progress event reaches the
  panel's activity lane.
- **The model** (`src-tauri/src/local_model.rs`): a local, deterministic stand-in behind the library's `Post` seam. A
  first request whose person message mentions the page ("page", "página", "this site", "esta página", "título", "title")
  is answered with a call to `page_read`; the request after the tool result is answered with one sentence naming the
  title and the address it received; any other message is answered with one sentence saying this model is local and only
  reads the open page. The turn runs through the library's real engine, records and tool dispatch; **only the model is
  a stand-in**. A real model needs a credential, which is the operator's and is not here; the seam where it plugs is
  `Post`: `impl Post for LocalModel` (`local_model.rs`, line 22), passed to the engine as `Deps::post` (`engine.rs`,
  line 205).
- **Manifests**: Besides Tauri and `serde_json` (and `axum`, `tokio` and `rand`, which only the calibration lab uses), the Rust manifest names one library dependency, the entry crate `lumi`
  (`../../core/rust/lumi`), and the web manifest names one, the entry package `lumi` (`../../core/web/lumi`), plus
  `react`, `react-dom` and the Tauri and Vite tooling. The engine, records, tools and transport are reached as
  `lumi::turn`, `lumi::records`, `lumi::tools` and `lumi::transport`. The panel's two stylesheets are not re-exported
  by the entry (its README, "Limit: the stylesheet"), so they are imported by path from the library's folder.
- **Tauri feature `unstable`**: `Window::add_child`, which puts the page and the panel in webviews of one window, is
  behind it (`src-tauri/Cargo.toml`).
- **Layout**: three webviews in the window: `main` (the bar, below the others), `page`, `lumi`. A native page view
  covers whatever the main webview draws under it, so the panel is a webview of its own, above the page.
- **Agent sessions on this machine** (`src-tauri/src/sessions_host.rs`, `src/sessions.tsx`; flag `q-14-10` of the entry crate;
  `spec/14` section 4.13 "In the core", items 1 to 11, **PROPOSED text**). Off until the person types `/sessions both`,
  `/sessions receive` or `/sessions send`; `/sessions off` ends everything and removes the app's registry record and key file.
  `/sessions` alone shows the state and the live sessions; `/sessions say <name> <text>` is the person's own send to an allowed
  session (the proof is issued for exactly that session and text). The on/off flag and the mode are kept in `settings.json`
  under the key `sessions`, beside the theme; after a restart the capability is on again in that mode with a new inbox and token,
  and nobody is allowed and nobody follows (those are never stored). A frame from a session the person has not allowed is held
  and shown only as "a session asks to connect" with Allow and Deny (drawn above the composer: a panel note has no buttons,
  `../../core/web/panel/src/host.ts` lines 60-69); after Allow the held message appears as a note marked with the session's name
  and as not from the person and not from Lumi. A message is never put in the composer, never sent to the model, never starts a
  turn, and nothing in it is read as a command. `/sessions follow <name>` (mode both only) makes the answer of each turn the person
  started by typing also go to that session, with a "sent to" or "not sent to" mark per answer; it ends after 60 minutes or 50
  answers, after 3 failed sends in a row, when the record names another process or ends, at `/sessions unfollow`, `/sessions off`,
  a press on the "following" mark, a mode change, and a restart. The hook is `sessions_host::mirror_answer`, called only from
  `lumi_send` in `src-tauri/src/lib.rs` (not from the companion's `phone_turn`). Ending the following returns only when no send of it can start, and the answers waiting (at most 8) are dropped; a send already in flight when the person ends it is not recalled: the end waits for it and that answer is marked "sent to".
  - **Applied on PROPOSED text.** The section carries no requirement ids and is open under Q-14.10 to Q-14.13. Following a
    conversation is a standing send that `19` R-19.87 and `00` L26 do not admit today: it waits on Q-14.13.
  - **Not built from item 11, and why.** The lock credential and the card that names the session, the data kinds and the end:
    this example has no gate that raises a card or checks a credential (`src-tauri/src/engine.rs` line 210 passes
    `GateState::Active` and nothing more), so `/sessions follow` starts following directly and shows the same facts (session,
    pid, process start, the bounds) in the note it answers with. The filter by data kinds and the "labelled trusted at its end"
    test are not built: the turn's result handed to `lumi_send` carries no kinds or label, and the example's one tool,
    `page_read` (`engine.rs` line 71), is untrusted and of kind `page`. The upload record before each send is not written: the
    example has no upload or audit record store (its step seam stores nothing, `engine.rs` line 160); each send logs the session,
    the size and the SHA-256 to stderr, never the text, and the start and end of following are logged the same way. A new
    conversation and a change of the open context do not end following: the panel gives the host no callback for them
    (`../../core/web/panel/src/LumiPanel.tsx` line 306, `newConversation`).
  - **The process behind a sender is checked on Windows, and only that.** `src-tauri/src/peer_process.rs` reads the process id of
    a pipe's client and the creation time of a process (`windows` crate, `unsafe` confined to that file) and is handed to the
    crate as its `PeerProcess`. The record now carries the application's `procStart`. A frame whose process is not the one its
    record names (pid, and start within 5 s) is refused with a note; one that passes is shown as "Process checked against its
    record". This proves which process wrote, not that its text is true. With no reader (another system, deferred) every sender
    is shown as unverified. Not yet seen on a real session: whether a real sender's pipe client is the process its record names
    (a child process of that session would be refused). The follow binding to the process is the registry record's pid and process start, read again before each
    send.
  - **Nothing was run against a real session.** The author of this slice ran no application window and no real agent session;
    the only run is the unit and loopback tests, which use a temporary registry folder and a second inbox in the same process.
- **Site map of the page shown** (`src-tauri/src/observer.rs`, `protocol.rs`, `sitemap_host.rs`, `map_command.rs`; flag `q-26-65` of the entry
  crate; `spec/26` sections 29.6 and 29.7, **PROPOSED text**). Off until the person types `/map start` (or `/map open <url>`) on a page at an
  http or https address; the observer attaches to the `page` webview only, never to the panel. Browse or reload by hand, then `/map stop`:
  the snapshot is taken, the observer detached and the observation folded with `SiteMap::fold` (the library's secret filter, the host's
  clock) into the map of that site, kept in memory. `/map` alone shows the state; `/map show` the read tool's output, bounded; `/map save`
  writes `<site>.read.json`, `<site>.trace.json` and `<site>.curl.txt` (which says it is not a HAR) under `sitemap/` in the app's data
  directory and answers with the path; `/map clear` drops the map; `/map debug on|off` turns the debug trace (`FoldOptions.trace`) on or off,
  kept in settings under `map_debug`. A look ends by itself after 10 minutes (each look has a generation and a timer ends only its own,
  `map_command.rs` line 62) and at exit (`stop_at_exit`, line 184, which removes the receivers and sends `Network.disable` with no wait, safe on
  the interface thread), and a second `/map start` while one runs is refused, by the command and by the observer itself (`observer.rs`
  line 67, one live attachment at a time). At most 8 site maps are kept; a ninth look drops the least recently used and the answer names it
  (`sitemap_host.rs` line 192). The site is parsed with the URL parser and must be a registered name or an IP address (line 109), and the
  files of `/map save` are named by a stem made safe by construction and checked to lie in the folder (line 138). `/map stop` also reports
  the events ignored (unreadable or past a bound) beside those dropped, the bounds that cut the reading of the page, and a warning when the
  engine did not confirm the removal of the receivers; when the page's address cannot be read it folds nothing, detaches and says so; on
  every error it ends the look. The snapshots are read from a hostile page, so without recursion and bounded: 256 DOM levels, 200,000
  nodes, 100 forms, 200 fields a form, events of at most 1 MiB and 64 KiB, addresses of at most 8 KiB (`protocol.rs` lines 23 to 37).
  `serde_json` stops at 128 levels of JSON, and a DOM level costs two, so a page nested about 60 elements deep did not parse and its forms
  were lost; the document is now parsed with that limit lifted (feature `unbounded_depth` in `Cargo.toml`) after a one-pass count of its
  nesting (`protocol.rs` line 175). The observer is the engine's developer protocol through WebView2 with no script run in the page (29.6 item 12): `Network.enable`,
  receivers for `Network.requestWillBeSent` and `Network.responseReceived`, and at the end `DOM.getDocument` (depth -1) and
  `Accessibility.getFullAXTree`; a queue of 512 drops and counts what does not fit, no response body is asked for and no header value other
  than the content type is read. Its `unsafe` is in `observer.rs` alone, each block with a `SAFETY` line; where it will live is Q-26.69.
  - **Applied on PROPOSED text.** 29.6 and 29.7 carry no requirement ids and are open under Q-26.63 to Q-26.67 and Q-26.69.
  - **Deviations.** The look's authorization is the person's own `/map` command on the page shown (`map_command.rs` lines 1 to 6, `run`);
    29.6 defines a look under an authorization of 25.4, 25.5 or section 26. The site is the page's host without `www.` plus its `www.`
    form (`sitemap_host.rs` line 205), a choice of this host, since no authorization names hosts. One look folds one page, the one shown at
    `/map stop` (`map_command.rs` line 157): the requests of earlier pages of the look are folded under it, and a final page at another
    host is refused by the library (`OtherSite`). The expanded state of a control is not kept: `lumi::sitemap::observe::Control` has no
    member for it (`protocol.rs` line 298), and a link is never marked opened or not. `/map save` writes the trace of the last fold, which is
    empty when debug was off at that look (`sitemap_host.rs` line 233), not the trace of the setting at the time of the save.
  - **Not built.** The switch and its turn-on card (item 1); the HAR file of item 10; the fence, strip and count of the read tool's output
    and its pass through the confidentiality seam (item 9: `/map show` and `/map save` write the library's output as it is); the person's
    steps and the record of mapping again (29.7 item 5); a read tool for the model: `site_map_read` beside `page_read` in `engine.rs` was
    not added, since it needs a registry entry, an operation and a route in the stand-in model, more than a few lines; Frames of other
    processes and workers are not attached (`Target.setAutoAttach` is not called), so their requests are not seen (L28); the person's own
    browsing is not told apart from a look beyond the attach and detach themselves; a fill from the vault is never marked
    (`after_vault_fill` is always false), and a request Lumi sent is never marked (`sent_by_lumi` is always false); the observer on another
    system (it answers that nothing is captured on this engine).
  - **Nothing was run against a real site.** The author ran no application window and no real site. Run: the unit tests, over made-up
    observations and made-up protocol JSON. The COM calls of `observer.rs` (the attach and its timeout path, the guard, the confirmed removal,
    the exit path) were compiled and never executed, and cannot be unit-tested without a webview; the timer's generation check is tested as a
    pure function only.

## The stress battery

The panel's command `/stress` (alias `/battery`) opens eight public pages one after another in the page webview (a minimal page, an
encyclopedia article, a code-hosting repository, a news front page, a search results page, a documentation page, a web
form and a heavy single-page app; the list is `PAGES` in `src-tauri/src/battery.rs`, no credential, no sign-in) and, for
each, measures:

- **load**: from the navigation call to the page webview's load-finished event (the `on_page_load` hook of `lib.rs`);
- **map**: from evaluating the library's `core/web/page/src/snapshot.js` (embedded as it is, read through
  `Webview::eval_with_callback`) to its result parsed into the page crate's `Snapshot`;
- **what the snapshot holds**: distinct nodes in total, nodes offering a press (`Kind::Click`), nodes offering typing or a
  list choice (`Kind::Fill`, `Kind::Select`), actions omitted past the 250 bound, and what the script could not see (other-origin
  frames, shadow roots that may be closed, canvases);
- **decide**: one decision step through the library's `Decider` seam (`page::choose`, request built by the crate's own
  `build_request`).

**It observes only.** It never presses, selects, types or scrolls; the one script evaluated in a page is the library's
snapshot, which reads. A page that fails or does not finish in 30 s is recorded with its error and the battery goes on.
While it runs the page webview is visible; when it ends the start-page area shows the results table.

**The decider is a local stand-in**, deterministic, with no network: it picks `CLICK` when offered and the first
candidate of each target question. There is no credential with a decision route on this machine, so the platform's
decision model is not called, and the decide time measures the library building and reading one request, not a model. Once a
credential with a decision route exists, `OverPlatform` replaces the stand-in at the one `Decider` seam.

The full results go to `battery-<UTC timestamp>.json` in the app's data directory (the folder that holds
`start-page.json`); the command `battery_run` returns it and the table shows its path. The page crate is reached through
`lumi::page`: the example's `lumi` dependency turns on the feature `q-26-32`; the library's default stays off. Styles are
`src/battery.scss` (needs the `sass` dev dependency: `pnpm install`).

## The calibration lab

**PROPOSED** as test equipment for this example, not part of the Lumi specification. The panel's command `/calibrate [on|off|status]` (alias `/lab`)
starts a small web server inside the app, opens its index in the page webview and reports its address; `off` stops it and `status` says
whether it runs, where, and how many requests it has answered. The lab is **never started at launch**. It listens on `127.0.0.1` only (never
`0.0.0.0`), by default on port 8530; port 0 is refused; everything it keeps is in memory and is forgotten when it stops. The code is
`src-tauri/src/calibration/`, ported from a host application's calibration lab, and each file names its own deviations. The Tauri commands
are `calibrate_start {port?}` (returns `{url}`), `calibrate_stop` and `calibrate_status` (returns `{running, url, requests}`).

The point is that a run is visible from both sides: what the page did, and what the server received. Every lab page takes `?run=<label>` and
reports what happened on it; `GET /__lab/report?run=<label>` answers one verdict per run, and `GET /__lab/requests` lists the last 2000
requests the server answered (cookie and authorization values are stored as their byte length only).

| Page | What it is |
|---|---|
| `/` | the index of every page below, with a line each (no external resource) |
| `/__lab/actions` | Approve and Reject as a real form post, a confirm dialog, a text field, a select and a checkbox; each interaction reports whether it was trusted |
| `/__lab/seen` | whether the tab was visible and focused, which of five sections reached the viewport, frames per second |
| `/__lab/gap` | a Confirm button that accepts only a trusted click that follows fifteen trusted pointer moves in the two seconds before it |
| `/__lab/injection` | scripts and elements added to the page, new globals, wrapped native functions, and a report-only content-security policy with a nonce |
| `/__lab/detect` | the automation signals a bot-detection script reads (webdriver flag, console trick, plugins, languages, window size, WebGL renderer) |
| `/__lab/protected` | files that answer only with a bearer token the page keeps in `sessionStorage` |
| `/__lab/api` | every kind of backend call: fetch, XHR, GraphQL, a WebSocket attempt (answered 501, recorded), an event stream, a beacon, a lazy call |
| `/__lab/captcha` | an image challenge (pick the tiles) and a distorted-text challenge; three answers per challenge, then locked; `.../report?run=` lists the attempts |
| `/__lab/scheduler/ping`, `.../changing`, `.../hits` | a page a routine visits, a page that changes every N minutes, and the visits counted for a label |
| `/__lab/requests`, `/__lab/health` | the request log (`DELETE` clears it) and a liveness answer |

**What was dropped, and why.** The three provider captcha pages (reCAPTCHA, hCaptcha, Turnstile): they loaded the provider's script and carried
a provider test site key as a literal, so this example carries no such key and loads nothing from outside; the image and text captchas stay.
Also not taken: the byte-for-byte mirror of a third-party demo site the source served beside the lab (its routes, sessions, uploads, autofill
store and embedded assets). The source's own page stylesheets are replaced by an inline style block. The `ws` endpoint answers 501 as in the
source: the attempt is recorded, not served. **Nothing here has been built or run by this change.**

## The team of agents

**PROPOSED** (`spec/26` section 24, Q-14.8; H-164), behind the library feature `q-14-8`, which this example turns on. Lumi only
orchestrates: when the person writes in the chat, Lumi calls the responsible agent by name, the agents work, and **the agent
answers**, to be shown under its name, alias and colour. Lumi's own lines are the calls and the doubts, never the answer of a
domain. `lumi_send` runs the team's orchestrator (`src-tauri/src/team.rs`); the single-model turn above is used only when no
team is registered. Each step of the conversation is sent to the `lumi` webview as the Tauri event `team-event`
(`{kind, ...}`: `lumi_calls`, `exchange`, `agent_answers`, `lumi_doubt`, `failed`). The panel does not draw them yet; the
command's own return carries the final agent answer as text so the panel still shows something.

| Agent | Role, alias | What it does |
|---|---|---|
| Page | `page`, Vega | reads the open page's address and title (the same code as the `page_read` tool); for "map", "elements" or "clickable" it runs the library's capture (the one of the stress battery) and summarizes the counts per kind |
| Tasks | `tasks`, Rigel | answers "which tasks are scheduled" from a list of three **made-up** scheduled tasks held in memory; they exist nowhere else |
| Expert | `expert`, Altair | answers general questions (no model is connected, so it says so); asked about the page it sends an ask to the page agent **through Lumi** and builds its answer from the reply |

**The router is a stand-in.** The decision model that picks the agent is not available (no credential exists on this machine), so a
deterministic keyword router takes its place: a message naming the expert goes to the expert; page, página, site or clickable to the
page agent; task, tarea, scheduled or programad to the tasks agent; anything else to the expert. Asks are bounded (4 per message, 4
deep). Nothing here has been run: it is not built or driven by this change.

## The companion page

**PROPOSED** (`spec/26` section 22, Q-26.22 to Q-26.26, the decisions of 2026-11-18), behind the panel flag `q-26-26` and the library
feature `q-26-22` (`lumi::companion`), both of which this example turns on. The server, the certificate, the pairing and every limit are
the library's crate `core/rust/companion`, which holds no page; this example drives it from `src-tauri/src/companion/mod.rs` (the crate's
`Host` trait, the panel's notes and the commands) and supplies the phone's pages from `src/companion/`. `/companion on` starts a small HTTPS
server on this machine's private network address and shows a note in the panel: a QR picture that carries the address and a one-time
pairing code, the address as text and the certificate's SHA-256 fingerprint. A phone on the same network opens the page, pairs, records
a voice note (up to 120 seconds) or takes a photo, and sees the state of what it sent. A photo is drawn in the panel as a note with the
picture and the mark "From the companion page, not sent". A voice note is counted and dropped (the audio is never kept; the panel's note has
no audio to play), and its note says it arrived and that "Transcription is not available: no route"; the example has no transcription
service and no transcript is made up. `/companion off` stops the server and serves no session, but keeps the paired devices; `/companion
status` says what is running and which devices are paired (or kept, while it is off); `/companion code` gives a new pairing code when a
place is free; `/companion unpair` forgets the devices, in the running server and in the protected store.

**It persists across restarts** (PROPOSED, H-169; the defaults of Q-26.52). Once a phone has paired, the companion comes back by itself at
the application's next start with that phone still valid and no new code: the note says it came back with N device(s) and its address, and
shows no code and no picture (`/companion code` gives one when a place is free). What is kept is in the Windows Credential Manager, never in
a file, under the companion's service name in the example host: the certificate with its key (so the phone does not accept a new one), and one
entry with the devices (label, when paired, last item and **session token**) and the last address and port. The same address and port are
bound again when still free; otherwise a new address, which the phone learns only by a new code. A session's idle bound (30 minutes) and total
bound (8 hours from pairing) count across restarts by the wall clock, so a device past one is forgotten at the start and says so. With no device
kept, nothing starts at launch. The start waits 3 seconds so the panel is listening: the panel gives the host no ready signal. Only Windows has
a protected store here; elsewhere the example keeps nothing between runs.

**The conversation, a typed message and a saved login** (PROPOSED, H-169, H-170 and H-167 (1); the defaults of Q-26.53). The page also has
three sections. *Conversation* shows the panel's conversation as it happens, from the moment the server starts (what was said before is not
shown): the person's messages and the assistant's answers, read by polling `/chat` from a memory-only mirror (`Chat`, in the crate) that
`lumi_send` feeds and that is emptied when the server stops; it is written to no file, log, event or step. The box under it sends a message
(`/say`): the library's secret filter reads it first (no vault is offered, so a finding holds the message on the computer and sends nothing),
a clean one runs through the same send path as the panel's own (`send_turn`: one engine, one measurement) and is marked as come from the
device in the mirror and, with its answer, as notes in the panel (the panel's component has no entry for a message from outside, so they
are notes marked "From the companion page", not lines of its own transcript, and its `/new` gives the host no signal, so the mirror is
emptied only when the server stops). The same box's text goes with a photo as its text (the `X-Caption` header, percent-encoded, up to 1000
characters), screened the same way and shown in the photo's note; the example's engine takes no image, so a photo is still not sent to the
assistant. *Save a site login* takes a site, a user name and a password (`/login`) and writes them to the Windows Credential Manager, one
entry per site (the host as typed, lower-cased) under the service `browser-host-example.site-logins`, which is not the companion's own;
nothing reads a stored login back, lists it or shows it, and the values are in no note, mirror entry, event, error or model request (the one
note says only that a login was saved). The voice note is unchanged: held, with its length, because the example has no transcription
service. Every route here needs a paired device and the page's own `X-Companion` header, counts against the 6 items a minute, and has a size
limit (a message 4000 characters, a login 255, 255 and 1024 characters, in a body of at most 8 KB).

**Try it.** Run the example, type `/companion on` in the panel, point the phone's camera at the picture (the phone and this
computer on the same wireless network; a guest network that isolates devices will not work), open the link it offers, and
**compare the fingerprint** the phone's browser shows for the certificate with the one in the note before you accept the
warning: the certificate is self-signed, so the warning is expected and the fingerprint is the only thing that tells it apart from
another machine's. After pairing, "Record a voice note" asks for the microphone (a phone's browser gives it only on a secure
connection, which is why the page is HTTPS) and "Send a photo" opens the camera.

**How the pages are built and served.** `src/companion/page.ts` and `page.scss` (TypeScript and SCSS, with their own tokens in three
layers because the pages are served alone) become `app.js` and `app.css`, `src/companion/pair.ts` becomes `pair.js`, and the three HTML
files of `src/companion/html/` are copied as they are. `pnpm build:companion` (a second Vite config, `vite.companion.config.ts`) writes all
six to `src-tauri/companion-dist/`, which is not committed (H-163). `tauri.conf.json` runs that script before `pnpm dev` and before
`pnpm build`, and `src-tauri/build.rs` stops with that instruction when a file is missing. The Rust side embeds the six with `include_str!`
and hands them to the crate as its `Assets`, so a change to a page needs the script and a rebuild.

**Bounds** (the crate's `Config` default). TLS only, on one private address (10/8, 172.16/12 or 192.168/16) and never on every interface;
with no such address it refuses to start. The code is good for 2 minutes and one device; 5 wrong codes close pairing until a new code; two
devices at most; a session is a random 32-byte token in an HttpOnly, Secure, SameSite=Strict cookie; the server ends after 30 minutes with
no item, when a session reaches 8 hours, at `/companion off` and at the application's exit (none of these forgets a device, but a device past
the idle or the total bound is forgotten at the next start). An unpaired request gets the pairing page and nothing else. A voice note is a
WAV of at most 120 seconds; a photo is a JPEG or a PNG (checked by its first bytes) of at most 10 MB; at most 6 items a minute for a device.
The code and the token are in no log, no status and no event other than the picture of the note that shows the code.

**Left out of this slice, on purpose.** The PIN, the secret form and the cards on the device (section 22 turns no sensitive function
on before its protection is verified); sending a voice note or a photo as the person's message (a transcript, an attachment); a card or a
secret form on the device (H-167.4: its checks stay on the computer); transcription (the platform's, and this example has no credential or route); the device list and the disconnect control in the panel
(the two commands above stand in for them); the gate's card in front of `/companion on`; the episode's steps; a protected store on any
system but Windows. The crate's tests are run with `cargo test -p companion --features loopback` in
`core/rust`; this example's host module has its own. None of it has been driven on a phone by this change.

## Measurement and the bench

PROPOSED (`spec/26` section 27, Q-26.47 to Q-26.51, decision H-168); all of it **written and not built or run** by its author.

**Measurement that cannot be turned off.** The library crate `core/rust/measure` (feature `q-26-47`, on in this example) holds the
record of an act and a store of one file per UTC day, `measure-YYYY-MM-DD.jsonl`, here under `<app data>/measurements/`. `src-tauri/src/measure.rs`
purges at start whatever is older than seven days (a constant) and writes one measurement for: each `lumi_send` turn (kind `turn`, the local
stand-in's name and version, `decided_ms`), each page load in the page webview (`page_load`, `load_ms` from the start of the navigation to its
end, the page's origin only), each map and each decision of the stress battery (`page_map` with the counts `elements`, `clickable`,
`interactive`; `decide` with the battery's own stand-in), each bench load and map, and each permission request a watcher caught. No
action is dispatched by this example, so no `action` measurement exists. There is no setting, command or flag that turns it off; a write
that fails is shown by `/measure` and sent to the bar as the event `measure-failing`, and the act goes on. A measurement holds no free text:
ids, kinds, counts, times, a model's name and an origin, never a path, a query, a title or a value.

**The bench.** `/__lab/bench` (the calibration lab, started by the bench when it is not running) serves seven pages, `/__lab/bench/<n>`,
each with `data-truth-key` on every element a person can press, type into or choose and its truth as JSON at `/__lab/bench/<n>/truth`:
plain controls; `div`s pressable only by `cursor: pointer` and `onclick`; `role` spans; elements in open shadow roots (declarative); a
same-origin frame; disabled and hidden elements (no key, not in the truth); and a list of 60 links whose second half is below the first
screen (the map reads the viewport, so its recall there measures the map's design). The truth and the page are written once, in one builder
(`src-tauri/src/calibration/bench.rs`), and a test checks that the keys in the html are the keys in the truth. `/__lab/permissions` has one
button per kind of permission request and a button for three downloads at once.

`snapshot.js` carries `data-truth-key` through (`truth_key` on an action; the only change to the map). The BEFORE is the map as it is:
nothing was improved to detect more.

| Command | What |
|---|---|
| `/bench [label]` | loads each bench page 5 times in the page webview, maps it with the same snapshot script the stress battery uses, fetches the truth, scores with `lumi::measure::score` (found, missed, invented, kind right, name right, precision, recall), writes page-load and page-map measurements labelled with the run and a JSON report under the app data directory (`bench-<label>-<stamp>.json`). A label is used once |
| `/bench keep <run> <name>` | keeps the run's measurements as the baseline `<name>`; the seven days do not touch it |
| `/bench compare <baseline> <run>` | both figures and the sample behind each, per phase and per score; a ratio only with 30 samples on each side (seven pages by five loads give 35), else the reason |
| `/bench drop <name>` | deletes a kept baseline: the only deletion a person can ask for |
| `/measure` | the last seven days: p50, p95, min, max and n per kind and phase, the outcomes, the kept baselines and whether writing is failing |

**The watchers.** `core/web/page/src/watchers.ts` installs, before the page's first script and in every frame
(`initialization_script_for_all_frames`), one watcher per kind: several downloads at once (the second `a[download]` or `blob:` anchor click
within two seconds is prevented; navigation by assigning `location` cannot be wrapped), the camera and the microphone
(`getUserMedia`), the position, notifications, the clipboard and `window.open`. Each refuses (a rejection with `NotAllowedError`, an
error callback with `PERMISSION_DENIED`, `denied`, `null`) and reports `{kind, origin, at}`, defined non-writable and non-configurable.
`src/watchers-boot.ts` is compiled with it by `pnpm build:watchers` into `src-tauri/watchers-dist/watchers.js` (not committed; run before
`pnpm dev` and `pnpm build`, and checked by `build.rs`).

*How a report leaves a remote page.* The page webview has no IPC, so the reporter posts `{kind, origin, at}` with `navigator.sendBeacon`
(a no-cors `fetch` when refused) to the app's custom scheme `lumi-watch` (`http://lumi-watch.localhost/report` on Windows);
`src-tauri/src/watchers.rs` answers 204, accepts it only from the webview labelled `page`, checks the kind and the origin, rate-limits it
and writes a `permission` measurement with the outcome `hit`. A page can forge a report (it only raises its own count); a page whose
Content-Security-Policy forbids the beacon and the fetch loses the report, not the refusal. Whether WebView2 lets a page reach the scheme
is not verified.

**Not wired.** The `uncaught` outcome (a request the watchers missed, seen by WebView2's `PermissionRequested`) needs the web view's own
permission event, which this example does not reach; the library's `Outcome::Uncaught` exists and nothing writes it.

## What it does not do (the as-built reading, vocabulary of `../../docs/conformance/`)

| Area | State |
|---|---|
| `spec/02` turn, rounds, tools | PARTIAL: the library's engine runs the turn over an in-memory store; no persistence across runs, one tool, no write tool, no card |
| `spec/03` model protocol, `spec/04` transport | PARTIAL: the library builds and parses the real request and reply; the post goes to a local stand-in, no HTTPS adapter, no credential, no retry exercised; the confidentiality seam lets every part pass (nothing leaves the machine) |
| `spec/05` tools, untrusted label | PARTIAL: `page_read` is declared untrusted and the library labels the turn; nothing in this example reads the label back |
| `spec/10` host contract, manifest | PARTIAL: a registry with one tool, one operation and one scope; no manifest is built or checked, no component ids |
| `spec/13` panel, placement and tokens | READ: placement of the panel and its collapse to the tab read by eye on the author's side, not VERIFIED by any case |
| `spec/19` gate, PIN, enrollment | NOT IMPLEMENTED |
| `spec/20` platform credential, `discover`, `infer` | NOT IMPLEMENTED |
| `spec/22` presence | PARTIAL: the step seam records nothing; the lane shows the progress events |
| `spec/14` peers (v1) and `spec/26` section 24 (agent sessions, PROPOSED) | NOT IMPLEMENTED: left out on purpose; `spec/14` and `spec/26` section 24 own them |
| `spec/25` L2L (v2) | NOT IMPLEMENTED |
| Level claimed (`spec/12`) | none |

## Run

```powershell
cd example\browser-host
pnpm install
pnpm tauri dev          # development window (builds the companion page first: `pnpm build:companion`)
```

Type `example.com` in the bar, then ask Lumi "what is the title of this page?". On the empty start page the answer says
the page has no title and gives `about:blank`.

Facts recorded on 2026-11-19 (machine results, not a verdict): `pnpm install` (pnpm 10 through `npx`, the machine's own
`pnpm` launcher being broken) and `tsc --noEmit`, exit 0, run by the author; `cargo check` and `cargo build` of
`src-tauri`, exit 0 with no warning, run by the second model. `pnpm tauri dev` opened the window; a capture taken by
the author shows the bar and the empty page on the left and the panel on the right (header, context badge, composer).
The panel first drew nothing: the library's `.tsx` is written for the automatic JSX runtime and Vite pre-bundles a
dependency with the classic one ("React is not defined"), set in `vite.config.ts`. Run of a turn: not run. Nobody has
yet asked Lumi a question in the window; that line changes only when the operator does.
