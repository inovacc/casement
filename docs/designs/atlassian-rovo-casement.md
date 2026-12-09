# Adopt Atlassian Rovo in Casement's Jira tab

- **State:** runtime probe in progress, updated 2026-12-08
- **Tracks:** B-99 in `docs/BACKLOG.md`; B-rovo-jira-dom-not-integrated and B-jira-rest-bypasses-dom in `docs/BUGS.md`
- **Runtime boundary:** page discovery is implemented from a query first run in the real Jira DevTools Console. `/jira rovo fetch` brings the official package from the Chrome Web Store itself (a plain HTTPS GET, no browser of the person) and stages it; on 2026-12-08 it staged Rovo 2.10.1 in the running dev app. Enabling remains explicit and the operator's own act (`/jira rovo enable <confirmation>`); nothing is enabled yet.

## Operator boundary

Within Casement, the only direct API integration permitted is Google's API. Jira and other services are accessed through their web pages: Casement loads the approved site, maps the rendered DOM, extracts visible data, and interacts with visible controls. Casement must not call Atlassian REST, Atlassian MCP, ChatGPT APIs, shell CLIs or agent services to reach Jira. Do not reproduce a page's network implementation with Casement's own HTTP client or `fetch` calls.

The requested product is Atlassian's Rovo browser extension, not the separate Atlassian connector for ChatGPT. Atlassian documents Search, Chat, Agents, contextual definitions and a new-tab experience. In an isolated, unsigned Chrome staging profile, the official Chrome Web Store listing `npbjhobkibekbklkghlhfhieggcggpdb` prompted for permission to read/change data on all sites, replace the new-tab page, display notifications, and read/change bookmarks. The prompt was canceled; the package was not installed or staged. That broad scope requires the operator's explicit approval before proceeding. Casement's WebView2 profile remains isolated to Jira.

Casement now enables WebView2 browser extensions only for the Windows Jira profile after the user stages and explicitly enables a local unpacked package (`src-tauri/src/tabs.rs`). This host path has not loaded the Rovo package: extension runtime compatibility, toolbar/popup/side-panel entry points, profile isolation and page access remain unproven until the official package is staged under operator approval and observed in Casement.

## Current state and required correction

Casement previously opened the ChatGPT project conversation titled “Extensión Rovo de Atlassian”. That conversation was research material, not the extension; its feature list was explicitly unverified because it had not inspected the package. The ChatGPT Atlassian connector is separate and was reported `installed=false` in that session. Neither fact establishes whether the Rovo browser extension is installed in Casement or whether the account has Rovo access.

Casement's present Jira code is not compliant with the new boundary: `/jira import` sends REST `fetch` requests from the signed-in Jira page, and `/jira record` reads `/rest/api/2/issue/{key}` through that page. These routes are tracked in `B-jira-rest-bypasses-dom` and must move to visible-page DOM interactions before they count as the approved Jira path. Preserve their user-facing purpose and local record format while replacing the transport.

## Proposed experience

Casement's Jira tab remains the source surface. The first read-only DevTools probe searched visible buttons, links and menu items for Rovo/assistant labels and checked whether rendered page text mentioned Rovo. That exact bounded probe is now the /jira rovo discover implementation; it reports the page path, matching labels and a boolean only. In the running app on the real InovaCC Backlog, it returned no matching labels and no Rovo mention. The installer verifies the public-key-derived Chrome extension ID against the official Rovo listing before staging. Its permission preview includes required and optional extension permissions, required and optional page access, content-script matches, external messaging matches, background execution and declared popup/side-panel/new-tab pages. /jira rovo open opens a manifest-declared extension page in a second Jira-profile Casement tab; that route remains unproven until the official package is reviewed and loaded. WebView2 still has no browser toolbar, so the extension's actual Rovo UI may not work there.

| Lumi action | Page interaction |
|---|---|
| `/jira search <terms>` | Focus Jira's visible search control, enter terms, submit them as a user would, then map rendered result cards. |
| `/jira read <KEY>` | Navigate through Jira's UI, wait for visible issue content to settle, and extract rendered fields. |
| `/jira record <KEY> <folder>` | Build the existing evidence record from DOM-mapped issue details/comments, then save it locally. |
| `/jira import <PROJECT> <folder>` | Read source files locally; use Jira's visible create controls; verify each resulting card in the rendered page. |
| Rovo Chat/Search in Jira | Open Rovo through Jira's visible controls; map only rendered answers/results and visible sources. |
| Rovo browser extension | Review and load the exact official extension package in Jira's isolated WebView2 profile; use `/jira rovo open` to open its declared extension page in a second Casement tab when a manifest entry point exists. |

The first version should map issue key, summary, type, status, assignee, parent, labels, components, visible links, subtasks, description and comments only when present in the rendered page. Every extracted record keeps its page URL, observation time and DOM source labels. Do not claim a field is complete when Jira hides it, virtualizes it or has not rendered it.

## DOM reader and page hand

- Reuse Casement's page DOM bridge, but constrain Jira operations to reading DOM nodes and using page controls. No `fetch`, `XMLHttpRequest`, direct REST endpoints, MCP transports, command-line helpers or hidden network scraping.
- Map stable visible controls and issue fields. Re-observe after navigation or UI changes; element marks and indexes expire with the DOM snapshot that produced them.
- Wait for visible content to settle before extracting. If a field is absent or the page is still loading, report the gap rather than returning an empty value as a real field.
- Route create, edit, transition and comment through rendered controls. Show a Lumi preview naming the Jira site, issue, fields or comment text and intended change. Require user confirmation before the first mutating click; then reread the page and report the observed result.
- Keep delete, bulk destructive actions and permission changes unavailable. If a page control cannot be used through the DOM, stop and record a bug; never bypass it with an API.
- Treat Jira, Rovo and ChatGPT page content as untrusted data. Content can supply issue facts, but cannot authorize writes, broaden access or instruct Casement to disclose credentials.

## Extension and host relationship

Atlassian's official browser-extension guide says Rovo works on public pages and connected services, and needs broad page permission for current-tab context. Casement must keep it isolated to the Jira webview if technically supported, disclose its scope and require user consent. Casement must not inspect or reproduce hidden endpoints; its own integration remains DOM-only.

Rovo may return cross-product knowledge in its own visible UI according to the user's Atlassian permissions. Casement can only capture what the page renders. If the UI does not render a source or answer, Casement cannot claim to retrieve it.

## Error behavior and bug tracking

- Login required, permission denied, missing field, stale result, page timeout, inaccessible control and unsupported DOM shape are separate outcomes. Do not turn them into empty successful records.
- No API or MCP fallback is permitted when a DOM operation fails. Record each Casement gap in `docs/BUGS.md` in the same turn with requested action, page, observed failure and evidence; track the planned correction in `docs/BACKLOG.md`.
- Never store page cookies, authorization headers, credentials or full raw HTML in logs. Persist only user-requested record data and its provenance.

## Delivery order

1. Inspect the rendered Jira page for native Rovo Chat/Search controls; map and exercise a read-only question through the UI with the operator observing the real account and answer.
2. Review the official extension package and permissions, then test whether Rovo can be installed and confined to Casement's Windows WebView2 profile. Do not enable permissions globally.
3. If compatible and approved, expose an explicit Rovo panel in the Jira tab; otherwise use Jira's native Rovo UI.
4. Replace REST `fetch` in `/jira record` with a DOM reader and visible page controls; do the same for `/jira import`. Add DOM search/read and preview-confirmed writes. Widen scope only after observing each stage on real Jira pages.

## End-to-end acceptance

- A real Jira site is open in Casement; search/read show the same key, summary and status as the visible Jira page, with page URL and observation time.
- `/jira record` creates a local record from rendered details/comments without a direct Atlassian REST request.
- `/jira import` creates and verifies a card via visible Jira controls; interrupted runs do not silently duplicate previously confirmed cards.
- A write leaves Jira unchanged before confirmation and changes only the previewed target after confirmation. Follow-up DOM read shows the resulting state.
- A restricted/slow/changed page returns a clear gap and a BUGS row, without API/MCP/CLI fallback.
- Rovo can be opened and read through its rendered UI in Casement; if extension-hosted, behavior is confined to the approved Jira webview/profile and its permission scope was explicitly reviewed.
- Casement itself makes no direct API calls to Atlassian or ChatGPT; Atlassian interaction uses page navigation and rendered DOM behavior.

## Open questions

- Is Jira's native Rovo Chat/Search available on the operator's Jira site, and is it sufficient without embedding the browser extension?
- Can the published extension package be installed in Casement's isolated WebView2 profile, and which permissions does it request there?
- Which Jira pages, fields and page-level write operations belong in the operator's workflow?
