# Stabilization: everything open, and the goal drawn from it

<!-- rev:004 (RFC 3339) 2026-12-09T17:39:42Z -->

## Progress (branch `fix/stabilization`, PR #8)

| Ladder step | State on 2026-12-02 |
|---|---|
| 1. Workstreams | #2 and #3 closed as superseded; #4 ready for review; the submodule edits on specs#47 and google#2; the main checkout's work on #7 and specs#48 (every file compared); cross-mail worktree removed. Left: #4 reviewed and merged or split (the operator); the main checkout's reset (refused by the permission check; its content is on the remote) |
| 2. Build and walk §3.B | `task build` exit 0 (12m 26s), `task run` started Casement; the walk not started: the Windows session is locked (the desktop hand `session_locked`) |
| 6. BUGS and BACKLOG normalized | inconsistency 1 closed in `f1601b6`; 3 and 4 in `b2bd1f6`; 6 (the order table) still open |

The operator asked on 2026-12-02 for every open item of Casement (bugs, backlog, workstreams) in one file, the
inconsistencies that stand in the way, and a goal that stabilizes the application. Sources read at `0f9d027`
(`feat/cross-mail`): `docs/BUGS.md` (42 rows), `docs/BACKLOG.md` rev 071 (19 ordered slices, 6 AJS rows, B-01 to
B-91 and one loose row), the untracked `docs/BUGS.md` of the main checkout (6 rows, the Codex session's), `gh pr list`,
`git worktree list`, and the repository manager's worktree and janitor reports.

## 1. Workstreams (state at 2026-12-02 15:55 UTC)

| Workstream | Where | State found | What normalization does |
|---|---|---|---|
| PR #4 `feat/cross-mail` | worktree `B:\platform\worktrees\inovacc_casement_cross-mail` | draft; 201 commits over `origin/main`, first one 2026-11-21 (11 days, limit 2); pushed (`0f9d027` = remote); submodules `shared/google` and `shared/specs` hold uncommitted edits (1 and 10 files, the Codex session's) | the submodule edits go to branches of their own repositories; the Taskfile takes #3's tasks; PR marked ready for review; worktree ended through the repository manager |
| PR #2 `feat/base-start` | remote only | open, not draft; all 60 commits are inside `feat/cross-mail` | closed as superseded by #4 |
| PR #3 `chore/taskfile` | remote only | open; `Taskfile.yml` for main's old single-crate layout, sets `CARGO_TARGET_DIR` in the file (against the global Taskfile rule); conflicts with #4's own `Taskfile.yml` | its tasks (`run:dev`, `run:dev:cdp`, `run:debug`, `lint`, `fmt`, `fmt:check`, `check`, `package`, `build:release`, `frontend:*`) carried into #4's Taskfile for the workspace (BACKLOG B-76); #3 closed as superseded |
| PR #6 `docs/vision-v2` | remote only | open, ready, mergeable, docs only | stays open for review (an ended feature: ready, no worktree) |
| `docs/vision` (PR #5 closed) | local and remote branch | its commit `f59058d` is not in `docs/vision-v2` (v2 rewrote `docs/VISION.md`) | kept; deleting it is the operator's call (it removes `f59058d` from every branch) |
| Main checkout `B:\platform\inovacc\casement` | base `main` | 1 commit ahead of `origin/main` (`ef5f10e`, also on `chore/taskfile` and `docs/vision-v2`, so on the remote); 12 tracked files modified (+337 −64: `lib.rs`, `map_command.rs`, `lumi.tsx`, `Cargo.*`, README…), untracked `discovery_console.rs`, `Taskfile.yml`, `docs/BUGS.md` (Codex's 6 rows), an empty `docs/BACKLOG.md`, `docs/evidence/b3`, `docs/.project/align` | the uncommitted work goes to a branch through the repository manager with a draft PR; setting the checkout back to `origin/main` is asked of the operator (destructive) |

## 2. Inconsistencies found

1. **BUGS.md has no title, rev tag or table header**: the file starts at the row `B-vault-flaky`. Rows carry 4 or 5
   columns. Most say `open`, `fixed…` or `observed…`, and B-lumi-stops-at-gap has no state cell.
2. **Two BUGS.md files**: the main checkout's untracked one (Codex: CAS-001, CAS-002, INT-001, B3-001, B3-002,
   CV-001) is not in any branch. Mapping: CAS-001 = B-mail-natural-language-search; CAS-002 is stale (the engine has
   `mail_search` and `mail_read` since B-mail-not-live); INT-001 is a connector of the Codex session, not Casement;
   B3-001 = B3-portal-cv-upload; B3-002 = B3-listing-metadata-conflict; CV-001 points into
   a folder outside this repository that the operator ruled out, and has no Casement owner.
3. **Rows closed but still listed as open work**: B-03 (closed by P2c), B-19 (fixed by B-build-cache-bloat), B-23
   (the same test as B-vault-flaky), B-37 (closed 2026-11-22), B-50 (closed 2026-11-25), B-76 (the branch has had a
   Taskfile since B-runtimes-worker-missing), AJS-4 "done (this commit)" (it is `0f9d027`).
4. **Columns broken in BACKLOG's "Found while building" table** (header Id | What | Seen | Blocks): B-61 to B-91 put
   a state in a fifth cell or omit Seen/Blocks; B-otp-from-mail is a bullet outside the table.
5. **Two operator statements of the same day disagree**: c6b3391 turns on WebView2's own password saving and autofill
   in every tab (`src-tauri/src/tabs.rs:364-379`, "que me pregunte si quiere guardarlo, como Google y Edge"), and
   B-webview-password-save says the vault is the one store and those settings must be off. One must be withdrawn.
6. **The order of work is not the work done**: BACKLOG's ordered slices stop at P5b-1 (next: P5c, P5d…), while the
   branch since then built mail, ChatGPT export and consult, peers, hunter, Instagram, the vault fill and the AJS rows,
   none of them in the order table.
7. **"Fixed" without a run**: the rows of §3.B say fixed or built and have never been seen in the running application (list in
   §3.B). Casement has not been started with the build of `0f9d027`.
8. **One feature branch carries everything**: PR #4's title names cross-mail, ChatGPT and /consult; it holds 201
   commits from base to AJS-4 (11 days). No review can cover it as one change.
9. **The repository manager's janitor reports `feat/cross-mail` as "neither integrated nor backed up"** although
   `feat/cross-mail` and `origin/feat/cross-mail` are both `0f9d027`: its report is wrong or stale here.
10. **The build that was tested and run was not the committed one**: `task test`, `task build` and the live B3 runs
    of 0f9d027 compiled the uncommitted edits in `shared/google` (`src/gmail.rs`, link destinations) and
    `shared/specs` (`PanelHost.debugMode`, R-02.100, H-198 to H-201), while the commit pinned `d421aee` and `28d3a46`.
    Closed in the commit that adds this file: the edits are `inovacc-shared/google@ff473c2` (PR google#2) and
    `inovacc-shared/specs@95a6140` (PR specs#47), and the pins point at them; the trees are byte-equal to what was
    built (`git diff --quiet <commit>` on both before the move).
11. **Other repositories' leftovers seen on the way**: the specs worktree `inovacc-shared_specs_lumi-platform-command`
    (branch with no upstream, 11 files uncommitted, last commit 2026-11-19) and the specs main checkout at `0d60f0a`
    while `origin/main` is `c6f8400`. Neither is Casement's; both are for the specs session and another session.

## 3. Everything open, by what closing it needs

### A. Seen working on the operator's machine, waiting only for the operator's word to close

B-chat-overflow-x · B-vault-fill-flow · B-mail-link-canonicalization · B-lumi-page-leaks-url-token ·
B-mail-link-open-unavailable · B-page-link-routing · B-page-open-home-tab · B-lumi-debug-mode-fails · B-78.
Partly: B-mail-not-live (failure paths open), B-mail-read-unavailable (batch reads), B-google-api (Drive, Calendar).

### B. Fixed or built in code, never observed in the running application (one build of `0f9d027`, one run)

| Row | What to see |
|---|---|
| B-runtimes-worker-missing | `task run` builds `casement-worker`; Browser and Job Search start their runtimes, no quarantine |
| B-jobs-search-reverts | `/app open Job Search <search URL>` stays on the search |
| B-mail-overconstrained-intent, B-mail-repeated-search | one natural request, one provider search, the cache reused |
| B-lumi-page-inspection-metadata | `/learn inspect` shows id, class, title |
| B-lib-tests-dont-start | a file dialog opens in the running app (comctl32 delay-load) |
| B-export-throttled | the growing 429 waits stay under ChatGPT's limit |
| B-build-cache-bloat | the next incremental build's size |
| B-62 | `/mail meaning` leaves the window responsive |
| B-77 | `ask_peer` with the messaging shell refuses a call with no grant |
| B-29, B-45, B-47 | the `/postings` numbering, the cut line, pack 0.2.2 on a real page |
| AJS-2, AJS-3, AJS-4 | a Job Search listing recorded as seen; the guard's output on `page_read` and `mail_read`; `seen_postings_to_rank` in Lumi; migrations 3 and 4 on the real store |

### C. Open defects with no fix yet (these make the application unstable or untruthful)

| Row | Kind |
|---|---|
| B-lumi-ig-order | Lumi states a feature that does not exist ("Keeper") and has no tool for an order it was given |
| B-seen-not-listing | `/seen` lists a help link and none of 15 postings |
| B-pack-deadline | a pack waits 4 s on a tab that is not live instead of `not_found` |
| B-consult-last-main-thread | `/consult last` waits on the main thread until its own timeout |
| B-declare-all | every tool declared on every turn; unrelated tools called and failing |
| B-vault-flaky (= B-23) | a vault test fails about 1 run in 6 of the full suite |
| B-tab-url-unreadable | no command says a tab's current address |
| B-gmail-signin-noop (= B-51) | a link that opens a window does nothing in a page |
| B-locale-fixed | the panel's language is fixed to `en` |
| B-map-spa-api | `/map` keeps one view and none of the app's own API hosts |
| B-consult-once-cap, B-chatgpt-project-chat, B-chatgpt-file-download | consult limits |
| B-lumi-company-jobs | `/jobs company` missing (the address half is done) |
| B-mail-natural-language-search | Gmail coverage not shown complete |
| B-lumi-stops-at-gap | Lumi reports a page gap instead of inspecting (partly built: `/debug`, `page_learn`, `/learn`) |
| B-vault-notice-silent | an error dropped with `let _ =`; whether the notice exists is the operator's call |
| B-webview-password-save | see inconsistency 5 |
| B-vault-form-in-lumi | parked by the operator |
| B-21, B-36, B-39, B-40, B-55, B-56 | `/runtimes` restart count, raw `/tools call` output, untested broker paths, a slow page, `--open` dropped, `tsc` on the dirty specs tree |
| B-14, B-17, B-18 | page watcher reports dropped; the history misses asking/thinking/answer; refused turns and failed writes unrecorded |

### D. Outside Casement (recorded, not Casement's to fix)

B3-portal-cv-upload, B3-profile-update-blocked, B3-listing-metadata-conflict (B3 and LinkedIn data); B-60 and B-59
(the messaging shell's classifier and crates); B-64 (the platform's `decide` capability); B-50 and B-82 (the specs library and its
pin).

### E. Decisions owed by the operator

AJS-5 (the source of the CV facts) · the CV upload route on B3's portal · inconsistency 5 (password saving) ·
B-vault-notice-silent · B-16 (`/map`, `/measure`) · B-22 (Home becomes the app) · B-27 (sealing a domain's store) ·
B-68 (Lumi conformance, waits for his word) · B-72 (the schedule, threshold, pace) · B-73 (inovacc-shared/jobs, one
sealing layer, jev vs packs, platformknowledge) · Q-P1 to Q-P7 of the design · P7 (`agenda` as a domain) · the
`docs/vision` branch · resetting the main checkout.

### F. Features not started or partial (not stabilization work)

P5c, P5d, P5e, P6, P7, P8, P9 · AJS-3b, AJS-4b · B-57, B-58 (left part), B-61, B-63, B-65 (retention), B-66, B-67,
B-69, B-70, B-71, B-72, B-74, B-75, B-79, B-80, B-81, B-83, B-84, B-85, B-86, B-87, B-88, B-89, B-90, B-91,
B-otp-from-mail, B-01, B-02, B-05, B-06, B-07, B-08, B-13, B-15, B-26, B-28, B-54.

### G. At the first release only

P3b-2 · B-04 · B-11 · B-30 · B-31 · B-32 · B-33 · B-34 · B-49 · B-10, B-24, B-25 (polish).

## 4. The goal

**Goal: Casement started from `main` with every row of §3.B observed in the running application and every row of
§3.C either fixed and observed or moved to §3.E/F with a reason, so that no row says "fixed" without a run and Lumi
says nothing that Casement does not do.**

Falsifiable done-signal: `docs/BUGS.md` has a title, a header and one state column whose values are only `open`,
`fixed, observed <date> <capture>`, `closed by the operator <date>` or `parked <reason>`; zero rows read "fixed in
code, unbuilt" or "unproven"; `main` holds the work of PR #4; one desktop-hand capture per §3.B row is linked from its row.

Ladder, in order:

1. Workstreams normalized (§1); PR #4 reviewed and merged or split by the operator; the main checkout back on `main`.
2. One build of `main`, `task run`, and the §3.B walk in the Lumi panel; each row closed or reopened with its capture.
3. The truthfulness defects: B-lumi-ig-order, B-seen-not-listing, B-declare-all.
4. The hangs: B-pack-deadline, B-consult-last-main-thread.
5. B-vault-flaky's cause; `task check` passing on `main`.
6. BUGS.md and BACKLOG.md normalized (inconsistencies 1 to 4 and 6); the order table rebuilt from what was built.
7. §3.E answered by the operator; what remains goes to §3.F.
