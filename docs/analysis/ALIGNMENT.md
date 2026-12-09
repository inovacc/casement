<!-- align head=57ab9cf date=2026-12-08 branch=main -->
# Casement — Alignment Brief

**Headline:** Tier unconfirmed · no horizon verdict · distance unavailable · current runtime behavior unproven.

## Verified state

- HEAD is `57ab9cf` on `main`, matching `origin/main`; working tree has changes to `docs/BACKLOG.md`, `docs/BUGS.md`, plus untracked `docs/designs/atlassian-rovo-casement.md` — _proof:_ `git rev-parse --short HEAD`, `git branch --show-current`, `git status --short`.
- A separate worktree is on `feat/mail-sync` at `91b4559`; `origin/feat/mail-sync` is not the current checkout — _proof:_ `git branch -vv`.
- Casement process PID 6580 was present at `C:\cargo-target\casement-mail-sync\debug\casement.exe` when queried, but no live Jira/Rovo DOM action was observed in this alignment — _proof:_ `Get-Process -Name casement`.
- Main has Gmail search/read handlers, while README says Gmail is not connected — _proof:_ `src-tauri/src/google_command.rs:144`, `src-tauri/src/mail_lumi.rs:23`, `README.md:11`. This does not establish a currently connected account or live access.
- Jira import and record call Jira REST through page `fetch` — _proof:_ `src-tauri/src/jira_import.rs:201`, `src-tauri/src/jira_record.rs:225`. This conflicts with the operator's DOM-only Jira rule and is tracked in `docs/BUGS.md`.
- The Rovo design and tracker edits are uncommitted. The design proposes Jira rendered Rovo UI first, with extension compatibility and permission isolation still unproven — _proof:_ `docs/designs/atlassian-rovo-casement.md` and dirty state above.
- Build/test/CI status was not probed. No `docs/analysis/ALIGNMENT.md` or `docs/.project/horizon/COMPLETION.md` existed before this brief — _proof:_ `Test-Path` returned false for both.

## The line

No confirmed ambition tier or fresh `/project:horizon` verdict is available, so distance-to-done and the completion line cannot be stated. The tier and DoD remain open questions; no completion claim is made.

## Drift reconciled

- **CONTRADICTION:** README Gmail wording is broader than the checked-in search/read implementation. Tracked as B-readme-gmail-state-ambiguous: clarify that handlers exist while account connectivity and coverage remain unproven.
- **DOM-only boundary deviation:** `/jira import` and `/jira record` still issue REST requests. The open bug B-jira-rest-bypasses-dom tracks replacement with rendered DOM reads and Jira controls.
- **PROMISED-BUT-ABSENT:** No DOM-native Rovo/Jira workflow is present. B-99 and B-rovo-jira-dom-not-integrated track the proposal; Rovo extension package compatibility and permissions are unproven.
- **STALE/branch scope:** mail-sync commits exist in a separate worktree/branch; do not treat them as delivered on `main`.
- **HARD-RULES:** The scout found no project-prefixed package names or missing `publish = false` in the inspected first-party Cargo manifests.

## Honest next move

1. Keep B-99 proposed until the operator reviews the DOM-only design and the real Jira page shows which Rovo UI is available.
2. Replace the Jira REST paths with DOM/page-control workflows after design approval; do not add API fallbacks.
3. Establish the project ambition tier and run the horizon assessment before stating distance-to-done.

## Open questions / Unverified

- Which ambition tier and DoD apply? No horizon assessment was available.
- Is a Jira account currently connected in this running Casement process, and does that site expose Rovo Chat/Search?
- Can Atlassian's published Rovo extension run inside Casement's isolated WebView2 profile with acceptable permissions?
- The user/account access to Jira, Rovo, and any connected products was not inspected in the current alignment.
- Gmail account connectivity, search completeness, and current runtime behavior remain unproven.
- Build, tests, lint, GitHub CI and release state were not probed.
