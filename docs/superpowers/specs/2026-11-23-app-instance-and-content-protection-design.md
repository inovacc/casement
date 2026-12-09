# Casement app controls and deep page access — design

## Intent

Give people visible controls for app-instance behavior and content protection, and give Lumi a permissioned way to understand and operate a site app. The motivating case is ChatGPT: Lumi currently sees only the page address and title, while the person expects it to understand the app's controls and activity without taking hidden actions.

## Current state

- `engine.rs::page_read` exposes only URL and document title.
- Windows `observer.rs` already uses WebView2 DevTools Protocol for an explicitly started `/map` look. It collects request/response metadata and, at stop, a bounded DOM/forms and accessibility snapshot. It does not fetch response bodies.
- `protocol.rs` filters DOM and network data; `pack_host.rs` only runs scripts compiled into Casement and checks app, pack, origin, and run state before doing so.
- Site app WebViews are per-app profiles. ChatGPT is registered in `apps.rs`, but currently has no page-reading pack.

## Approaches

- **Extend `/map`:** lowest initial implementation cost, but it is temporary, manually started, and designed for diagnostics rather than ongoing Lumi interaction.
- **Permissioned page access per app (chosen):** explicit Lumi slash-command grants, app allowlist, separate read/operate/request-control capabilities, visible access status and action approvals. This matches the expectation that the person can tell what Lumi is observing and doing, and can grow from ChatGPT to other apps.
- **Unrestricted page scripting:** broadest access, but it gives model-authored code a path to run in a remote site and makes the person’s approval boundary difficult to inspect. Excluded.

The chosen route reuses DevTools Protocol and the existing compiled-pack mechanism where they fit; `/map` remains a separate, manually initiated diagnostic.

## Goals

1. Keep the previously designed global switches: one tab per site app (default off) and whole-window content protection (default off).
2. Add deep-access permissions per site app, off by default. ChatGPT is the first deep page-control integration; the permission system itself applies to every site app.
3. When permitted, let Lumi inspect a bounded DOM/accessibility representation and network metadata (URL, method, status, content type, timing/resource category where available).
4. Provide controlled page actions through fixed, reviewed scripts and a narrowly defined action API. Show the intended action and target to the person and require approval before a page-changing action runs.
5. Allow request blocking or modification only when its separate request-control permission is enabled and the person approves each rule/change. Show an active indicator and an activity record with stop/revoke controls.
6. Keep observation and page actions scoped to the selected app tab and its registered allowed origin(s); stop observation on navigation outside the allowlist, tab close, app switch, revocation, or host shutdown.
7. Add a separate microphone permission per site app so Voice features can use the microphone in ChatGPT and other site apps. It is off by default and can be revoked in Preferences.
8. Make all permissions revocable and persistent in Casement settings; default missing settings to off.

## Data and safety boundaries

- Deep access is opt-in per app. The person sees which app is granted, whether page reading or request control is active, and the current operation before any mutating action.
- Read access does not itself authorize page mutation. Page actions, request block/modify rules, and form submissions require a visible approval with a clear target and effect.
- Lumi may select only built-in, reviewed actions. No arbitrary model-generated JavaScript is evaluated in the page.
- Microphone permission is separate from deep page reading, page actions, and request control. Allow only microphone requests from the active, approved site origin; camera and all other browser permissions remain denied. The operating system's microphone privacy permission must also allow access. The document-start watcher must stop preemptively refusing microphone use after the person grants it.
- First release reads request metadata only. It does not retain request bodies, response bodies, cookies, authorization headers, or other header values. Existing `/map` behavior remains separate and is not broadened by this feature.
- DOM output is bounded, excludes input values and secrets, and is treated as untrusted page content. It is not persisted beyond the current operation unless a later explicit product decision adds a disclosed history.
- Network controls are not silently installed. Each active rule is listed, attributable to the person-approved operation, and can be disabled. The UI distinguishes observing a request from blocking or modifying it.
- Content protection remains the whole Casement top-level window and may prevent the desktop hand or other capture tools from seeing it; it is not a guarantee against all capture methods.

## Non-goals for the first release

- Request/response body inspection, cookie/header access, or storage extraction.
- Background monitoring after the app tab is closed, model training, or silent persistence of page content.
- Arbitrary script execution, automatic form submission, or page actions without person approval.
- Cross-platform parity beyond Windows WebView2 for deep network inspection/control; unsupported systems must show which capability is unavailable.
- Per-site custom permission UI beyond the app allowlist and capability switches for the initial ChatGPT integration.
- Camera access. A microphone grant never grants camera access, including when a site asks for audio and video together.

## App controls

- Expose settings through Lumi commands rather than a separate modal.
- **Only one tab per site app:** default off. When enabled, opening an app selects its existing tab (active match first, then most recently used); legacy duplicates stay open. Browser tabs are unaffected.
- **Content protection:** default off. Apply immediately and before the main window is shown at startup. The splash screen remains capturable.
- **Deep page access:** default off per app; ChatGPT is the first integrated app, and the same per-app capability system can be enabled for other site apps. Present page reading, request control, and microphone access as separate capabilities. Show unsupported-platform limitations rather than silently implying protection or access.
- **Microphone:** default off for every site app. A person can grant it separately in Preferences. Explain that both Casement's site permission and Windows microphone privacy permission must allow access; do not grant camera access or other site permissions.

## Home app categories and icons

- Organize the app catalog into predefined categories and let the person filter the catalog by category. Categories are maintained in the app catalog in code for this first version.
- Keep the app icons in a fixed five-column grid, with rounded-square official brand marks and the app name underneath, following the supplied Samsung One UI Home screenshots. Keep existing official local marks and add official site-provided marks for missing brands; do not substitute generated lookalikes.
- Category labels are a builder call based on the current catalog; start with Browser, Social, Work, AI and Cloud, and assign every app exactly one category.

## UI sketch

```text
> /preferences
Only one tab per site app: off
Content protection: off
ChatGPT: page-read off · page-actions off · request-control off · microphone off

> /preference chatgpt.microphone on
Microphone access for ChatGPT is on. Windows microphone privacy permission must also allow it.

Home
  [All] [Browser] [Social] [Work] [AI] [Cloud]
  [rounded app icon] [rounded app icon] [rounded app icon] [rounded app icon] [rounded app icon]

Lumi action approval
  Target: ChatGPT · Send message
  Effect: submits the visible draft to ChatGPT
  [Cancel] [Approve once]
```

Supported names are single-instance, content-protection, and <app-id>.page-read, <app-id>.page-actions, <app-id>.request-control, <app-id>.microphone. Actions are on, off, or status; enable and disable are accepted aliases. The /preferences command lists every current value. These commands use the existing Lumi command surface and keep all capabilities separate.

## Constraints and implementation calls

- Reuse the existing `settings.json` store, per-app profile identity, `observer.rs` WebView2 access, `protocol.rs` bounded parsing, and `pack_host.rs` allowlisted script checks where appropriate.
- Keep operating-system-specific behavior behind the existing WebView2 boundary. Do not expose a remote page's origin to Tauri IPC as a privileged local origin.
- The builder must define a bounded, stable Lumi page-context shape and explicit action/request-rule interfaces; the model must not supply executable code.
- The current task remains one plan because the requested changes share the app catalog, Home surface, settings store, or Lumi access model. Plan order: fixed-grid app categories/icons, slash-command preferences and instance behavior, content protection, generic per-site permission and microphone foundation, ChatGPT page reading, then approved page actions and request control. Microphone permission is available to every site app from the first release.

## Approval boundary

This expanded document supersedes the short design. No product-code implementation begins until the person approves this design. After approval, update the implementation plan and request review of that plan before implementation.

## Technical references

- Microsoft WebView2 custom network request management: https://learn.microsoft.com/en-us/microsoft-edge/webview2/how-to/webresourcerequested
- Microsoft WebView2 API overview: https://learn.microsoft.com/en-us/microsoft-edge/webview2/concepts/overview-features-apis
