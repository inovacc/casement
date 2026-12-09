# Casement app controls and deep page access Implementation Plan

> **For agentic workers:** Use `superpowers:executing-plans` to implement this plan task-by-task. Steps use checkbox syntax for tracking.

**Goal:** Add a fixed-grid categorized app Home, persistent app-instance/content-protection controls, per-site microphone and deep-access permissions, and an explicitly approved Lumi path to read and operate site apps, starting with a real Voice flow and ChatGPT page interaction.

**Architecture:** Keep settings in Casement's existing `settings.json`. Preferences exposes global instance/content-protection switches and per-site permissions. The page host uses WebView2's existing observer for bounded, read-only context, fixed reviewed page actions behind a human approval surface, and WebView2 request interception only under a separate permission and visible approval. The generic permission foundation applies to every site app; ChatGPT is the first deep-access integration.

**Tech Stack:** Rust, Tauri 2, WebView2 DevTools Protocol and WebResourceRequested, TypeScript, HTML/CSS, existing settings, desktop operation through the desktop hand.

**Spec:** `docs/superpowers/specs/2026-11-23-app-instance-and-content-protection-design.md`

## Global Constraints

- All new preferences default off; a missing or malformed setting must not grant access.
- Microphone access is independent from page reading, page actions, request control, and camera access; it applies per site app and never enables the camera.
- Honor the active page's registered allowed origin and the operating-system microphone privacy permission.
- Never evaluate arbitrary model-authored JavaScript in a remote page; use only fixed, reviewed actions.
- Require visible approval before any page-changing action, form submission, or network request block/modification.
- Do not read or retain request/response bodies, cookies, authorization headers, or other header values for the new deep-access feature.
- Bound DOM/accessibility output, omit field values/secrets, treat page text as untrusted, and do not persist page content beyond the current operation.
- On navigation outside the app allowlist, tab close, app switch, revocation, or shutdown, stop the corresponding observation/control.
- Preserve all pre-existing dirty changes in the worktree.
- Do not add or run automated tests. Use the running application and the desktop hand for the requested user-path review; report raw observations and leave the product verdict to the person.

## Review Focus

- A microphone request after grant must reach WebView2; the document-start watcher must not still reject it before the permission handler. Confirm Voice in a site app, and confirm camera remains denied.
- A microphone request from a different origin or app must be denied even if one app has a saved grant.
- OS microphone privacy disabled, no microphone device, or app permission revoked must produce a readable reason and a path to fix it.
- A tab navigates during observation or a page action: stop/deny stale work and show that it did not run against the new page.
- Request control must show its rule and target before applying; revoke/stop must cease interception; unsupported WebView platforms must say the feature is unavailable.

---

### Task 1: Persist app controls and per-site capabilities

**Files:**
- Modify: `src-tauri/src/theme.rs`
- Create: `src-tauri/src/preferences.rs`
- Modify: `src-tauri/src/lib.rs`

**Interfaces:**
- Extend the existing unknown-key-preserving settings store with global `single_instance`, `content_protection` and a per-site permission map.
- Per-site capability keys: `page_read`, `page_actions`, `request_control`, `microphone`; every absent or malformed entry resolves to `false`.
- `preferences_get` returns global values and permission state keyed by registered site-app id.
- Setter commands persist one setting and return the authoritative resulting state; the content-protection setter also applies it to the `main` window.

- [ ] Add typed accessors and setters over `Settings::get_key` / `set_key`, preserving unrelated keys and returning readable errors.
- [ ] Add/register Tauri commands for reading and setting global and per-app values; reject unknown app ids and never accept an arbitrary origin from the frontend.
- [ ] Read saved content protection before building the main window and apply it to the main window only; leave the splash capturable.
- [ ] Run Casement and inspect Preferences reads, writes, reload persistence, and readable errors in the live UI.

**Done when:** the live Preferences surface can round-trip each setting, and startup applies saved window protection before the main window appears.

### Task 2: Expose preferences as Lumi slash commands

**Files:**
- Create: `src/preferences.ts`
- Modify: `src/lumi.tsx`

**Interfaces:**
- `/preferences` lists the current global and every registered app capability state.
- `/preference <name> <action>` reads or changes one setting; actions are `on`, `off`, `status`, with `enable`/`disable` aliases.
- Names are `single-instance`, `content-protection`, and `<app-id>.page-read`, `<app-id>.page-actions`, `<app-id>.request-control`, `<app-id>.microphone`.

- [ ] Add both slash commands to Lumi's existing host command list and implement them in `src/preferences.ts`.
- [ ] Parse exactly one setting name and one action; reject malformed commands, unknown app ids, non-site apps and unknown capabilities with concise usage help.
- [ ] Format `/preferences` output with all global and per-app states, including a reminder that Windows microphone privacy permission must also allow microphone access.
- [ ] Use the desktop hand in Lumi to list settings, query one, enable/disable global settings and a per-app permission, and inspect persisted state after restarting Casement.

**Done when:** a person can discover, grant, inspect, and revoke each capability using the documented Lumi slash commands; there is no Preferences modal.

### Task 3: Enforce one tab per site app

**Files:**
- Modify: `src-tauri/src/tabs.rs`

**Interfaces:**
- `app_open(id, app)` consults the setting from Task 1 before replacing the active tab.
- Select matching tabs active-first, then by descending `Tab::seen`; do not close, reload, or repurpose a tab.

- [ ] When enabled and the target is `Kind::Site`, select an existing matching app tab before the current replacement path.
- [ ] Leave Browser tabs unaffected and preserve the current behavior when the setting is off.
- [ ] In the desktop hand, open duplicate site tabs with the switch off, enable it, then open the site app again and inspect selection and tab count; repeat with an active matching tab and with only inactive matches.

**Done when:** opening a site app under the enabled setting selects an existing instance using the approved ordering; disabled behavior remains observable in the app.

### Task 4: Apply content protection at runtime and startup

**Files:**
- Modify: `src-tauri/src/lib.rs`
- Modify: `src-tauri/src/preferences.rs`

**Interfaces:**
- Runtime changes use Tauri's main-window content-protection API.
- Startup applies the saved value to the `main` builder before first display; splashscreen is unchanged.

- [ ] Wire the setter to persist and apply protection atomically from the person's perspective; return an error if application fails and keep UI state authoritative.
- [ ] In the desktop hand, toggle protection on/off and record the actual capture visibility while the state changes.
- [ ] Restart with protection enabled and inspect startup logs and initial window visibility; report any capture limitation without treating it as a failure of the feature.

**Done when:** the visible switch changes the main window immediately and saved state is applied before it is shown on a later launch.

### Task 5: Enable per-app microphone permission for all site apps

**Files:**
- Modify: `src-tauri/src/watchers.rs`
- Modify: `src-tauri/src/tabs.rs`
- Modify: `src-tauri/src/preferences.rs`
- Modify: `src/preferences.ts`

**Interfaces:**
- `page_builder` supplies a document-start watcher configuration derived from the registered app and its saved microphone permission; it does not accept frontend-supplied origin strings.
- The WebView2 permission handler allows only `PermissionKind::Microphone` for the approved current app origin when that app's saved permission is on; every other permission is denied.
- Camera remains denied even when a site requests audio and video together.

- [ ] Change the watcher setup so microphone is refused by default but no longer preemptively refused after the app's microphone grant; preserve refusal/reporting for all other watched kinds.
- [ ] Add a microphone-specific WebView2 grant check scoped to the current registered site app and its allowed origin; record the requested kind and origin without recording audio.
- [ ] Ensure navigation or revocation invalidates the old grant, and account for Windows' microphone privacy/device denial with a clear explanation in the UI.
- [ ] Run Casement and use the desktop hand with a real microphone: test denied-by-default, grant, ChatGPT Voice and one other site-app permission path, revocation, cross-origin denial, and camera denial. Report whether Windows itself prompts or blocks access.

**Done when:** a person can independently enable microphone access for any site app, use that app's Voice feature when OS permission permits, and revoke it without enabling camera or other permissions.

### Task 6: Give Lumi bounded page and network read context

**Files:**
- Modify: `src-tauri/src/engine.rs`
- Modify: `src-tauri/src/observer.rs`
- Modify: `src-tauri/src/protocol.rs`
- Modify: `src-tauri/src/map_command.rs` only where shared observer lifecycle requires it
- Modify: the Lumi host/panel interfaces that render tool activity and page context

**Interfaces:**
- Add a Lumi read tool distinct from current `page_read`; it requires the target app's `page_read` permission and a registered matching origin.
- Return a bounded structured page context: current URL/title, accessible controls/labels, permitted DOM structure and network metadata only; omit all field values and secret-bearing headers.
- Observer ownership is scoped to the selected page webview and stops on navigation, tab close, app switch, revocation, or shutdown.

- [ ] Reuse and adapt the existing DevTools Protocol observer so `/map` continues its manual diagnostic behavior and Lumi reads use the per-app permission/lifecycle.
- [ ] Add bounds and explicit truncation information to the Lumi context; treat every site-derived string as untrusted and do not store it after the active operation.
- [ ] Show the person when Lumi is reading page/network context and which app is in scope.
- [ ] Run Casement with the ChatGPT app and ask Lumi to identify visible page controls and recent request metadata; use the desktop hand and debug logs to inspect the result, revocation, navigation, and stop paths.

**Done when:** with the per-app read permission enabled, Lumi can describe the active page's visible structure and network metadata; with it off, the tool refuses without reading the page.

### Task 7: Add reviewed page actions with approval

**Files:**
- Modify: `src-tauri/src/pack_host.rs`
- Modify: `src-tauri/src/tools.rs` and page-action authorization plumbing
- Modify: `src-tauri/src/engine.rs`
- Modify: Lumi panel/host UI for approval cards
- Create or modify: the compiled, reviewed ChatGPT page-action pack

**Interfaces:**
- A page action is selected by a fixed registered action id and validated parameters, never by model-authored JavaScript.
- Before execution, the host presents app, target, and effect to the person; only a one-time approval authorizes the exact action and target.
- Approval is invalidated if the page URL, tab identity, or document changes before execution.

- [ ] Define a small ChatGPT action set against observed page controls (including draft entry and submit only as distinct actions); do not silently submit or invoke actions that expose data externally.
- [ ] Route action calls through the existing pack host's app/profile/origin/run checks and add one-time approval bound to the exact action, target and active document.
- [ ] Add cancel/approve UI and an activity record that distinguishes approved, denied, stale and completed actions.
- [ ] In the desktop hand, ask Lumi to prepare a page action, deny it, approve an exact action once, and navigate before approval to confirm stale approval cannot run.

**Done when:** Lumi cannot mutate a page without an explicit visible approval, and the person can see exactly what action is pending and what happened to it.

### Task 8: Add separately approved network request controls

**Files:**
- Modify: `src-tauri/src/observer.rs` or create a focused WebView2 request-control module
- Modify: `src-tauri/src/tabs.rs`
- Modify: `src-tauri/src/preferences.rs`
- Modify: `src-tauri/src/engine.rs` and request-control UI

**Interfaces:**
- Request rule shape is fixed and bounded: target app/origin, URL pattern, resource type, and one effect (`block` or an explicitly named safe modification).
- A rule is not installed until a human approves its exact effect and scope; each active rule is visible, attributable and revocable.
- Request and response bodies, cookies, authorization headers and arbitrary headers are inaccessible to the feature.

- [ ] Add a WebView2 `WebResourceRequested` handler isolated to the matching app webview and origin; observe requests only while the separate request-control permission is enabled.
- [ ] Stage a proposed rule in the UI, require approval before activation, show each active rule and its effect, and provide stop/revoke handling.
- [ ] Stop the handler when app permissions are revoked, the tab closes, the app switches, navigation leaves the allowlist, or Casement exits; surface unsupported platforms explicitly.
- [ ] In the desktop hand, inspect a staged rule, cancel one, approve one against a harmless test request, revoke it, and inspect activity/log output for scope and stop behavior.

**Done when:** requests are observed or controlled only within the saved app grant and approved rule, and every active effect remains visible and revocable.

### Task 9: Categorize apps and render a fixed official-icon grid

**Files:**
- Modify: `src-tauri/src/apps.rs`
- Modify: `src/home.ts`
- Modify: `src/tabs.css`
- Add: official local brand icons under `src/assets/brands/`

**Interfaces:**
- `AppInfo` includes exactly one predefined category per app: browser, social, work, ai, or cloud.
- Home renders category filters and a fixed five-column app grid; every app keeps an official local brand icon or a matching built-in Casement glyph.

- [ ] Assign each catalog app one category in `apps.rs`; return the category from `app_list`.
- [ ] Render category filters in Home and filter the catalog without changing the app-open behavior or session waiting state.
- [ ] Replace the responsive card grid with a fixed five-column layout and One UI-style rounded-square marks with labels beneath.
- [ ] Add official site-provided local icons for missing brands; keep existing local icons, and do not generate brand substitutes.
- [ ] Use the desktop hand to inspect Home at the current window size, select each category, open an app, and return to Home to check selection, icon readability and tab behavior.

**Done when:** every app appears in one category, filters show only their assigned apps, and Home keeps the fixed five-column official-icon layout.

### Task 10: Run the end-to-end app review with the desktop hand

**Files:**
- No planned source changes; fix any defects in the owning task files above.

**Interfaces:**
- Build and launch the actual Casement desktop app in the user's worktree; use the desktop hand to exercise the visible flows and inspect existing debug logs.
- Machine build output is recorded as a raw environment fact. Human review decides whether the app behavior and UX meet the request.

- [ ] Launch Casement and exercise Preferences, singleton behavior, content protection, microphone permission, and Voice in ChatGPT and another site app.
- [ ] Exercise Lumi page read, one denied and one approved page action, a denied and approved request-control proposal, then revoke all grants.
- [ ] Inspect app logs for permission, lifecycle, and readable-error details; do not record audio, request payloads or page secrets in the logs.
- [ ] Give the person a concise transcript of the desktop hand, exact unresolved observations, and the run command if the app could not be launched.

**Done when:** the actual UI path has been exercised and its observations are available for the person to judge. No automated check is treated as proof of user-visible behavior.
