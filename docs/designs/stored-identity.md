# SP-D1: stored identity and data layout
<!-- rev:004 (RFC 3339) 2026-12-31T09:38:13Z -->

*   **Author:** the operator (owner of the decisions); drafted by the Casement session
*   **Date:** 2026-11-22
*   **Status:** draft 2, one Goldfish round applied (three readers, 39 findings; what was done with each is in
    `stored-identity/review-1.md`). Every value marked PROPOSED is a default taken while the operator was away;
    "Open decisions" lists each one. Part P3b-1 may be built on the defaults, because it changes no folder and no
    Credential Manager entry. Part P3b-2 starts only on the operator's word
*   **Source:** the earlier umbrella design (removed from this repository) Q1, "Stored identity and data", the SP-D1 row
    and ST-04; `platform-architecture.md` lines 354 and 402; brief in
    `stored-identity/concepts_brief.md`
*   **Unblocks:** slice P3b (`docs/BACKLOG.md`, order rows P3b-1 and P3b-2; B-11)

## Overview

Casement stores data under names: two folders that Tauri derives from the application identifier, two Credential
Manager targets, and a family of key-derivation labels built from one constant. This document fixes those names, says
which build uses which, writes the folder layout down, and gives the one way data travels from the folders of today to
the permanent ones: by copy, at the first start of a release build.

The work is in two parts. **P3b-1** is done now, in the build the operator runs today: one definition of "which build
am I", a line on Home that says so, the start-with-Windows command decided by it, and a rule that no build sets a
vault up over a vault file it cannot open. **P3b-2** waits for the first release build, which does not exist: the
release configuration, the guard, and the copy ("the seeding").

**P3b-1 changes no folder and no Credential Manager entry on this machine.**

## The Problem

*   Every run uses the identifier `dev.inovacc.casement` (`src-tauri/tauri.conf.json:5`). ST-04 asks for two: a
    permanent one and a development one, so that "a development run writes under its own folder"
    (the earlier umbrella design, ST-04 and its rule).
*   The permanent value exists only as the default of an open question: `casement` (the earlier umbrella design, Q1).
    No document gives the development value.
*   Real data already exists under the identifier of today: the vault, the site profiles, the history, and the saved
    postings in `data\jobs.sqlite` (folder at `src-tauri/src/stores.rs:18`, file name `jobs_store::FILE` at
    `:35`, joined at `:49`).
*   The Credential Manager targets and the key labels do not come from the identifier. They are built from constants
    that already spell `casement` (`src-tauri/src/vault/labels.rs:5,11`, `src-tauri/src/credential.rs:28`). Two builds
    with different identifiers therefore share them.
*   The start-with-Windows entry and the recovery-words folder do not come from the identifier either (see "What Tauri
    does with the identifier" and R-21). Two builds share those too.

## Goals

*   G1. Fix the permanent identifier and the development identifier, with what each one names.
*   G2. The seeding deletes, moves, renames and writes nothing that exists today. (The development build goes on
    writing its own folders, as every run does today; that is not the seeding.)
*   G3. No sealed data becomes unreadable: no key-derivation label and no Credential Manager target changes.
*   G4. A development run and a permanent run never write the same folder. What they do share is listed, with the
    rule that makes each shared thing safe: the two Credential Manager targets (R-9, R-10), the start-with-Windows
    entry (R-6), the recovery-words folder (R-21).
*   G5. The data of today reaches the permanent folders without the operator copying anything by hand.

## Non-Goals

*   The product's name. It appears in the window title, the interface and the start-with-Windows entry
    (the earlier umbrella design, "Stored identity and data").
*   Sealing a domain's store (BACKLOG B-27). If decided, its label follows R-11.
*   The rest of the earlier job-search application's import (ST-45). See "ST-45".
*   macOS and Linux paths. Windows first.
*   An installer, an updater, a signed release.
*   Keeping the two sets of folders in step after the seeding (R-12).

## What Tauri does with the identifier

Read in the versions the lock pins (`Cargo.lock`: tauri 2.12.7, tauri-utils 2.10.4, tauri-build 2.7.6,
tauri-codegen 2.7.6, tauri-plugin-single-instance 2.5.5, tauri-plugin-autostart 2.5.1, auto-launch 0.5.0), under
`~/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/`:

| Fact | Where |
|---|---|
| The identifier is documented as "reverse domain name notation"; it may hold only letters, digits, hyphens and periods; it is used for "the path to the webview data directory" | `tauri-utils-2.10.4/src/config.rs:4129-4133` |
| The config, data, local-data and cache folders are the system folder joined with the identifier, unless the configuration sets `app > appDirectoriesOverride` | `tauri-2.12.7/src/path/desktop.rs:237-282` (the exception at `:238, 250, 262, 276`); the option at `tauri-utils-2.10.4/src/config.rs:3518` |
| A webview given no data folder gets the application's local-data folder, so it follows that override too | `tauri-2.12.7/src/manager/webview.rs:559-564` |
| The single-instance plugin creates a named mutex, a window class and a window, named by the identifier plus `-sim`, `-sic`, `-siw`. It creates no file and no folder. It runs as a plugin set-up inside `Builder::build` | `tauri-plugin-single-instance-2.5.5/src/platform_impl/windows.rs:81-93`; `src-tauri/src/lib.rs:344-349, 572` |
| The start-with-Windows entry is named by the package name, which is `productName` when set: `Casement` in every build. It is a value under `HKCU\SOFTWARE\Microsoft\Windows\CurrentVersion\Run` pointing at the running executable | `tauri-plugin-autostart-2.5.1/src/lib.rs:178-189`; `tauri-codegen-2.7.6/src/context.rs:250-253`; `src-tauri/tauri.conf.json:3`; `auto-launch-0.5.0/src/windows.rs:6, 41-48` |
| In the build script, the publisher falls back to the whole identifier when it has one segment. Nothing read there refuses one segment | `tauri-build-2.7.6/src/lib.rs:850-857` |
| A JSON text in the environment variable `TAURI_CONFIG` is merged into the configuration at build time. A shell that keeps it set changes every later build | `tauri-build-2.7.6/src/lib.rs:694-696` |

UNVERIFIED: whether the Tauri command-line tool (`cargo tauri build`) refuses an identifier of one segment, and which
folder its `--config` path is relative to. Its source is not in the registry folder. Case S-1 settles both and records
the exact command.

## Rules

### Identifiers and the kind of a build

*   **R-1. The permanent identifier is `casement`** (PROPOSED; Q1's default). If S-1 shows that Tauri's tools refuse
    one segment, it is `inovacc.casement`. Every name in this document that contains the permanent identifier is
    written `<permanent>` and follows that one value.
*   **R-2. The development identifier is `dev.inovacc.casement`** (PROPOSED): the value of today, unchanged.
*   **R-3. One definition of the kind of a build.** A new module `src-tauri/src/identity.rs` holds the two constants
    and one function, `kind(identifier) -> Kind`, with `Kind::Permanent` when the running identifier equals the
    permanent constant and `Kind::Development` for every other value. The compile profile is not part of it. The
    guard (R-5), the Home line (R-4), `/startup` (R-6), `/measure` and the seeding (R-13) read this function and
    nothing else to learn the kind.
*   **R-4. Home says which data it is.** In a build of kind Development compiled for debugging, Home shows message M-1 under
    the status lines. A Permanent build shows nothing, and so does a release build of today, which is what a person installs
    (2026-12-31, BUGS `B-home-shows-an-internal-folder-name`); there `/measure` says it.
*   **R-5. The guard (P3b-2).** A build of kind Permanent that was compiled with debug assertions ends at start with
    message M-2, as the first statement of `run()`, before `tauri::Builder` exists and so before any file, folder,
    mutex or window. It learns its identifier from the configuration compiled into the binary
    (`tauri::generate_context!()`), not from a path. A release-profile build under the development identifier is a
    Development build and runs.
*   **R-6. Start with Windows belongs to the Permanent build.** The entry is one registry value shared by both builds
    (see the table above). A Development build refuses `/startup on` with message M-3, whatever its compile profile;
    `/startup off` and `/startup status` work in both. Today the test is `cfg!(debug_assertions)`
    (`src-tauri/src/shell.rs:330`); it becomes `identity::kind`.
*   **R-7. No code holds a literal identifier outside `identity.rs`.** Paths come from Tauri's path resolver. The one
    stated exception is the seeding's source (R-13), which joins the system folders with the development constant,
    because a Permanent build's resolver cannot name another identifier's folders. The test value at
    `src-tauri/src/vault/transfer.rs:213` uses the constant.
*   **R-8. Which build has which (P3b-2).** `src-tauri/tauri.conf.json` keeps the development identifier. The
    permanent one lives in `src-tauri/tauri.release.conf.json`, holding only `{"identifier": "<permanent>"}`, given
    to the release build with `--config` by one command written in the README once S-1 has recorded it. A build made
    without that file is a Development build: the easy mistake lands on the safe side. `TAURI_CONFIG` is not used.

### Credential Manager targets and labels

There are two Credential Manager targets: `InovaCC.Casement.Vault.Master` (`src-tauri/src/vault/labels.rs:11`) and
`InovaCC.Casement.Lumi.Platform` (`src-tauri/src/credential.rs:28`). `InovaCC.Casement.Vault` (`labels.rs:15`) is a
Windows Hello key name, not an entry; nothing creates it today (`labels.rs:12-14`; its one use is
`src-tauri/src/vault/hello.rs:83-85`, never attached to this application's vault).

Every key-derivation label is built from the constant `APP = "casement"` (`labels.rs:5`):

| Label | Purpose | Where |
|---|---|---|
| `inovacc.casement.master.v1` | recovery phrase to master | `shared/masterkey/src/chain.rs:89-95`; `src-tauri/src/vault/vault.rs:398, 408` |
| `inovacc.casement.vault.v1` | master to the vault's key | `chain.rs:135`; `vault.rs:282`; assembled also at `src-tauri/src/vault/transfer.rs:42` |
| the envelope's key id | checked on every open of the master envelope | `shared/masterkey/src/envelope.rs:184-195, 437-440`; `vault.rs:265, 394` |
| `inovacc.casement.hello.challenge.v1`, `inovacc.casement.hello.wrap.v1` | a Hello-wrapped envelope (not used by this vault) | `envelope.rs:122, 140` |
| `inovacc.casement.<purpose>.v<N>` | any subkey | `vault.rs:292-295` |
| the `.kek-id.` and `.profile.v1:` forms | key ids and profile keys | `chain.rs:147, 161` |

*   **R-9. Both builds use the same two targets and the same labels, byte for byte as today** (PROPOSED). No `Dev`
    targets are made. Reasons, from the code: the transfer that copies a donor's entry accepts text only
    (`credential.rs:325-341`, `decode_credential` at `:170-187`) and a master envelope is binary
    (`envelope.rs:104-111, 198-207`), so a copy to another target would need new code that writes key material; and
    `vault\transfers.json` stores the target name and refuses a row whose target is not the running vault's
    (`transfer.rs:68-76`, `src-tauri/src/vault/donor.rs:415-417, 439-441`).
*   **R-10. The hazard of sharing, and its guard.** The two builds have two vault files (the development one and its
    seeded copy) and one master envelope. A vault set up again by either build would replace the envelope both files
    need. Therefore: **no build sets a vault up when a vault file already exists in its folder, and no build replaces
    an existing master envelope.** When the envelope is absent or does not open and the vault file exists, the vault
    is reported locked, Home shows message M-4, and nothing is written. Today's code departs from this:
    `Vault::state` reports `NotSetUp` whenever the target is empty (`vault.rs:301-304`), and `ensure` then sets a
    vault up unattended (`src-tauri/src/vault/mod.rs:129-139`) without looking for the file. Closing that is P3b-1
    work.
*   **R-11. `APP` and the version constants are never edited** (`labels.rs:1-5`). A change of label is a new constant
    beside the old one; data sealed under the old label is opened under the old and sealed again under the new, by
    copy, and both stay readable until the operator says the old copy may go.

The envelope and the target name, from the code, for whoever changes this later: a plain envelope (wrap 0) is not
bound to its target; `seal_none` and `Plain::open` take the application label and no target (`envelope.rs:198-207,
437-440`). A Hello envelope (wrap 1) is bound: the target is associated data (`envelope.rs:157-162, 450`;
`vault.rs:272, 412`). This application's vault is built without a Hello signer (`vault.rs:203-210`,
`vault/mod.rs:180`), so it is always wrap 0.

### Who owns the data of today

| | Option A: the data of today moves to the permanent name now | Option B: it stays where it is and seeds the permanent name later |
|---|---|---|
| What happens on this machine now | both folders are copied to the permanent ones at the next start | no folder changes |
| Development runs afterwards | start on empty folders: no vault file, no signed-in sites, no postings | keep everything they have today |
| Permanent runs | have the data at once, but no release build exists to run | get the data at their first start (R-13) |
| Risk | every run of today is a Development run, so the operator would see an empty application | the two copies drift apart after the seeding |

*   **R-12. Option B** (PROPOSED). The folders under `dev.inovacc.casement` are the Development build's from now on
    and are the seed of the Permanent build. After the seeding the two sets are independent: a posting saved in one
    is not in the other, and nothing synchronises them. The Development build keeps the operator's real vault and
    signed-in profiles for as long as he keeps running it; M-1 says so on Home.

### The seeding (P3b-2; the only migration)

*   **R-13. When and where.** In a build of kind Permanent, as the first statement of the `setup` hook: after the
    single-instance plugin has taken its mutex (so a second start never reaches it), before any window or webview is
    created (both windows are `create: false` and built later, `src-tauri/src/lib.rs:443-449`) and before any file
    is opened. The four folders are named `P-R`, `P-L` (permanent Roaming and Local, from the path resolver) and
    `D-R`, `D-L` (development, from the system folders joined with the development constant, R-7). A sibling is a
    folder beside a permanent one named `<permanent>.seeding-<UTC yyyymmddThhmmssZ>-<process id>`; it is complete
    when it holds `seeded.json`.

    | # | `P-R` and `P-L` | `D-R`, `D-L` | Siblings | Act |
    |---|---|---|---|---|
    | 1 | both exist | any | none | start; nothing is copied |
    | 2 | both exist | any | some | start; nothing is copied; incomplete siblings are removed |
    | 3 | neither | neither | none | a new installation: start empty, no marker |
    | 4 | neither | at least one | none | seed (R-14) |
    | 5 | neither | at least one | only incomplete | remove them, then seed |
    | 6 | neither | any | one complete pair with the same stamp | rename both into place (R-14 step 8), start |
    | 7 | exactly one | any | a complete sibling for the missing one | rename it into place, start |
    | 8 | exactly one | any | no complete sibling for the missing one | end with M-8 |
    | 9 | neither | any | complete, but not a pair with one stamp | end with M-8 |

    A sibling is a partial or whole copy this application made; removing an incomplete one touches no original.
    A development folder that does not exist seeds an empty permanent folder, so a seeding always ends with both
    permanent folders present.
*   **R-14. Order of acts** in rows 4 and 5:
    1.  If the mutex `dev.inovacc.casement-sim` exists, a Development build is running (it may be hidden in the
        tray): end with M-5. Nothing is copied from a running build, because a store read in the middle of a write
        can copy whole and be wrong.
    2.  Add up the bytes of `D-R` and `D-L`. If the drive of the permanent folders has less free space than that
        plus a tenth, end with M-6.
    3.  Copy each development folder to its sibling. Empty folders are copied. Each file keeps its last-write time;
        other attributes are not promised. Paths are handled in extended-length form. A link or junction in the
        source is not followed and fails the seeding (M-7, step "a link in the source").
    4.  For each file, compare a SHA-256 of source and copy. Compare the number of files.
    5.  Run `PRAGMA integrity_check` on every `.sqlite` file in the siblings, opened read-only.
    6.  Open the copied vault file read-only with the master envelope at the shared target. If the file exists and
        does not open, fail (M-7, step "the copied vault does not open with this account's key").
    7.  In the Local sibling, rewrite each `dest_path` of `vault\transfers.json` from the development vault path to
        the permanent one (`transfer.rs:109, 144-158`). It is the one stored value that names an identifier's
        folder; the target name in the same file stays, because the targets are shared (R-9). Then write
        `seeded.json` in each sibling.
    8.  Rename the Roaming sibling to `P-R`, then the Local sibling to `P-L`. Each rename is one act of the file
        system.
*   **R-15. `seeded.json`,** the same text in both permanent folders, kept there afterwards:

    ```json
    {
      "version": 1,
      "at": "2026-11-22T00:00:00Z",
      "build": "0.1.0",
      "stamp": "20261122T000000Z-1234",
      "from": { "roaming": "C:\\...\\dev.inovacc.casement", "local": "C:\\...\\dev.inovacc.casement" },
      "to": { "roaming": "C:\\...\\<permanent>", "local": "C:\\...\\<permanent>" },
      "roaming": { "files": 0, "bytes": 0 },
      "local": { "files": 0, "bytes": 0 },
      "rewritten": ["vault\\transfers.json"]
    }
    ```

    `files` and `bytes` count the source; the marker itself is not counted. A `from` path is `null` when that
    development folder did not exist.
*   **R-16. Failure and interruption.** Any failure in steps 1 to 7 removes the siblings this run made, leaves no
    permanent folder, and ends the application with the message of that step. It never runs on an empty permanent
    folder after a failed seeding. A failure of the second rename in step 8, or a process killed anywhere, is
    handled by the next start through the table of R-13: rows 5, 6 and 7 finish or redo the work without the
    operator; rows 8 and 9 end with M-8, which names the folders, and the operator decides.
*   **R-17. The source is only read.** The development folders are opened for reading and nothing in them is
    written, moved, renamed or removed, on any path above.
*   **R-18. What the copy carries.** Everything, the WebView2 profile folders included, as files. Whether a signed-in
    session survives a copy to another path is not promised: a site that asks to sign in again is the expected worst
    case, and the vault holds the sign-ins. The start shows no window while the copy runs; the size on 2026-11-22
    was 396 MiB in 2,599 files.
*   **R-19. Going back.** The development folders and the backup of 2026-11-22
    (`B:\backups\casement\20261122T002616Z`) are untouched by the seeding. Going back means running the Development
    build on its own folders: **everything saved in the Permanent build after the seeding is not there.** To seed
    again, the operator removes the two permanent folders himself; the application never removes a permanent
    folder.

### Messages

| Id | Text | Where it shows | Process exit |
|---|---|---|---|
| M-1 | `Development data: this build keeps its data under dev.inovacc.casement.` | Home, under the status lines, in a Development build compiled for debugging | runs |
| M-2 | `This is a debug build running under the permanent identifier "<permanent>". It will not open the owner's data. Build it without the release configuration.` | native message box and standard error | 2 |
| M-3 | `Start with Windows belongs to the released Casement. This is a development build, so it was not registered.` | the panel, from the app | runs |
| M-4 | `The vault is locked: its file is here, but the key that opens it is not in this Windows account. Nothing was changed.` | Home, the vault line | runs |
| M-5 | `Close the development build of Casement, then start this one again. Its data is copied only while it is closed.` | native message box and standard error | 3 |
| M-6 | `Casement needs <N> MiB free on <drive> to bring its data and found <M> MiB. Nothing was copied.` | native message box and standard error | 3 |
| M-7 | `Casement could not bring its data: <step>. Nothing was changed; the development data is as it was.` | native message box and standard error | 3 |
| M-8 | `An earlier start left the data half in place: <folders>. Casement will not guess. Nothing was changed by this start.` | native message box and standard error | 3 |

### Folder layout

As built today; each line is the same under either identifier. "Roaming" is `%APPDATA%\<identifier>`, "Local" is
`%LOCALAPPDATA%\<identifier>`.

| Path | Holds | Opened by | Where |
|---|---|---|---|
| Roaming `settings.json` | theme and shell settings | the shell | `src-tauri/src/theme.rs:28`, `lib.rs:436` |
| Roaming `casement.toml` | supervisor, domain and shell configuration | the shell, read only | name at `src-tauri/src/supervisor/config.rs:31`; resolved with `app_config_dir()` at `lib.rs:461`, which on Windows is the Roaming folder |
| Roaming `start-page.json` | the start page's list | the shell | `src-tauri/src/dial.rs:126`, `lib.rs:555` |
| Roaming `profiles\<site>\` | one WebView2 profile per site | the webview of that site only | `src-tauri/src/apps.rs:72`, `tabs.rs:224` |
| Roaming `profiles\<profile>.importing` | the staging folder of a profile being brought | the shell's import | `src-tauri/src/import.rs:111` |
| Roaming `data\<domain>.sqlite` | one store per domain | the broker only (ADR 0003) | `src-tauri/src/stores.rs:18, 35, 49` |
| Roaming `data\<file>.before-v<N>` | a store's copy from before a migration | the broker only | `crates/broker/src/lib.rs:272` |
| Roaming `measurements\` | `/measure` results | the shell | `src-tauri/src/measure.rs:81` |
| Roaming, the site-map save folder | `<site>.read.json`, `.trace.json`, `.curl.txt` | the shell | `src-tauri/src/map_command.rs:225-229`, `sitemap_host.rs:350-358` |
| Local `vault\casement.kdbx` | the vault | the shell's vault module only | `src-tauri/src/vault/mod.rs:116` |
| Local `vault\transfers.json` | the donors' transfer rows; each stores the vault's path and the envelope target | the shell's vault module only | `src-tauri/src/vault/mod.rs:185`, `vault/transfer.rs:186-197` |
| Local `history\history.sqlite` | episodes and steps | the shell's history recorder only | `src-tauri/src/history.rs:384` |
| Local `lumi\platform.json` | the model platform's address and settings, no key | the shell | `src-tauri/src/platform_config.rs:19` |
| Local `logs\supervisor.log`, `logs\worker-<domain>.log` | the supervisor's log and one per runtime | the supervisor | `src-tauri/src/supervisor/mod.rs:479, 1291`; folder at `lib.rs:462` |
| Local (root) | WebView2 data of the application's own window | WebView2 | `tauri-2.12.7/src/manager/webview.rs:559-564` |
| Roaming and Local `seeded.json` | the seeding's marker (Permanent folders only) | the seeding | R-15 |

*   **R-20.** A runtime (`casement-worker`) receives no path: its arguments are the domain, the hello wait and the
    debug flag (`src-tauri/src/supervisor/mod.rs:1209-1217`). Its log file is opened by the supervisor
    (`:1290-1291`).
*   **R-21. The recovery words are outside both folders and shared.** Whichever build sets a vault up writes
    `<Documents>\Casement\casement-recovery-words*.txt` (`src-tauri/src/vault/recovery.rs:31-35, 128-130`;
    `vault/mod.rs:131, 157`). This is a stated exception to "never the same folder". Each file says which vault it
    belongs to in its own header, `# Vault file: <absolute path>` (`recovery.rs:96-98`). Under R-10 a second vault is
    never set up beside an existing file, so on this machine the file that exists stays the only one. The seeding
    does not copy, move or read this folder.
*   **R-22.** A new stored thing is added to the layout table in the commit that creates it.

Noted, not changed here: the site profiles are under Roaming, which a domain account would copy between computers.
Moving them to Local is a separate decision (D-6).

## ST-45, "the rest of the earlier job-search application's import"

Out of SP-D1 (PROPOSED), for this reason: ST-45's whole text is "the earlier job-search application's import | CUJ 5"
(earlier umbrella design), and CUJ 5 speaks of "saved and hidden postings" with counts per kind
(same design). The earlier application's store holds eighteen kinds of record: candidate_fact, preferences, source_connection, employer,
job_posting, application, recruitment_interaction, link, evidence_record, action_task, source_health, profile_cache,
form_outcome, note, criteria, cv, search_map, company. P3a brought two (job_posting with its employer) and left out
hidden postings (an import from an earlier application, removed from the code; import sources are now local configuration, `transfers.json`). Each further kind needs a contract, a table and a
surface in Casement; none of that is identity or layout. The set belongs to the specification of the `jobs`
domain's data. Proposed first set for that document, so the question is not lost: hidden postings (CUJ 5 names them),
application, note, criteria, company.

## Changes

### P3b-1 (now)

| File | Item | Signature or change | Called by |
|---|---|---|---|
| `src-tauri/src/identity.rs` (new) | `PERMANENT`, `DEVELOPMENT`, `Kind`, `kind` | `pub(crate) fn kind(identifier: &str) -> Kind` | `shell.rs`, `first_start.rs` or `lib.rs` (Home), `measure.rs` |
| `src-tauri/src/shell.rs:330` | `startup_run` | passes `identity::kind(&app.config().identifier)` where it passes `cfg!(debug_assertions)`; `startup_command` takes the kind and answers M-3 | the panel |
| `src-tauri/src/first_start.rs`, `src/home.ts` | the Home view | one more field, the M-1 line when the kind is Development | Home |
| `src-tauri/src/vault/vault.rs:296-306` | `Vault::state` | target empty and the vault file exists is `Locked`, not `NotSetUp` | `vault/mod.rs` |
| `src-tauri/src/vault/mod.rs:125-140` | `ensure` | sets up only when no vault file exists; otherwise M-4 through the vault status | the first start |
| `src-tauri/src/measure.rs` | `/measure` | prints the identifier, the kind and the two folders | the panel |
| `src-tauri/src/vault/transfer.rs:213` | the test value | uses `identity::DEVELOPMENT` | tests |

### P3b-2 (at the first release build, on the operator's word)

| File | Item | Signature or change | Called by |
|---|---|---|---|
| `src-tauri/tauri.release.conf.json` (new) | the permanent identifier | `{"identifier": "<permanent>"}` | the release build command |
| `src-tauri/src/identity.rs` | `guard` | `pub(crate) fn guard(identifier: &str, debug: bool) -> Result<(), Message>` | first statement of `run()` in `lib.rs` |
| `src-tauri/src/seeding.rs` (new) | `plan`, `seed` | `pub(crate) fn plan(folders: &Folders, siblings: &[Sibling]) -> Act` (the table of R-13, pure); `pub(crate) fn seed(folders: &Folders, envelope: &dyn EnvelopeStore, clock, pid) -> Result<Seeded, Message>`; `Folders` holds the four paths, so tests pass temporary ones | first statement of the `setup` hook in `lib.rs`, for `Kind::Permanent` only |
| `src-tauri/src/seeding.rs` | the message box | `MessageBoxW` through the `windows` crate already in the tree | `guard`, `seed` |
| `README.md` | the release build command | the one S-1 recorded | people |

## Acceptance cases

### P3b-1, checkable today

| Id | Case | Instrument and expected value |
|---|---|---|
| B-1 | `kind` answers Permanent for the permanent constant and Development for the development one and for any other text | a test, falsified once |
| B-2 | No source file but `identity.rs` holds either identifier as a literal | a test that reads `src-tauri/src` |
| B-3 | Home shows M-1 in the build of today | a desktop-hand capture of Home; the exact text of M-1 |
| B-4 | `/startup on` answers M-3 whatever the compile profile; `/startup status` still answers | a test on `startup_command` with the kind as its argument; the panel's answer in the running build |
| B-5 | Envelope absent, vault file present: no set-up runs, the file is byte-identical afterwards, the status carries M-4 | a test with a memory envelope store and a temporary file, falsified once |
| B-6 | Envelope absent, no vault file: the vault is set up as today | the existing set-up test still passes |
| B-7 | `/measure` prints `identifier dev.inovacc.casement`, `kind development` and the two folders | the panel's answer in the running build |
| B-8 | Nothing moved: after the first start of P3b-1 the vault line says 44 entries and `/postings` says 129, as observed in P3a | Home and the panel in the running build |

### P3b-2, when a release build exists

| Id | Case | Instrument and expected value |
|---|---|---|
| S-1 | A release build with `tauri.release.conf.json` is accepted with the identifier of R-1 | the command, its exit code and output, recorded in the README; if refused, R-1's second value and this case again |
| S-2 | A debug build forced to the permanent identifier returns M-2 and creates nothing | a test on `guard`; a listing of a temporary root |
| S-3 | Every row of the table in R-13 leads to its act | one test per row on `plan` |
| S-4 | Seeding on temporary folders: both copied, hashes equal, `seeded.json` as R-15, the source byte-identical | a test |
| S-5 | A second start copies nothing | a test: the marker's `at` and every file time unchanged |
| S-6 | The development mutex exists: M-5, no sibling left | a test that holds the mutex |
| S-7 | A file changed between copy and hash, a store that fails its integrity check, a vault that does not open: each fails with M-7 and leaves no sibling and no permanent folder | three tests, one falsified |
| S-8 | `vault\transfers.json` in the permanent folder names the permanent vault path, and its rows are accepted by the transfer check | a test |
| S-9 | Killed during the copy, and killed between the two renames: the next start finishes without the operator | two tests on rows 5 and 7 |
| S-10 | At the first statement of `setup`, neither permanent folder exists yet on a fresh account | a test that starts the builder against a temporary root |
| S-11 | A dry run on the real folders: steps 1 to 6 into a temporary root on another drive, no rename | run by the main session with the operator's word; counts and hashes reported |
| S-12 | Both builds at once: two single-instance names, no shared folder; `/startup on` in the Permanent build registers its own executable | observed on the operator's machine |
| S-13 | After the first Permanent start: the vault line and `/postings` show the numbers the Development build showed just before | observed on the operator's machine; the two numbers are written down before the start |

P3b-1 is done when B-1 to B-8 hold. P3b-2 is a separate step: S-1 to S-10 are tests and a build; S-11 to S-13 touch
the operator's real data and run only on his word.

## Alternatives Considered

*   **One identifier, with `appDirectoriesOverride` pointing a development run elsewhere.** The folders and WebView2
    would follow the override. Rejected: the single-instance names still come from the identifier, so starting one
    build while the other runs would only bring the other's window forward, with nothing saying which data is shown.
*   **Permanent identifier in the base file, development in the override.** Rejected: forgetting the override would
    run a development build on the owner's data.
*   **Rename the development folders into place.** One act and no second copy, but it writes the old location and
    cannot be undone by doing nothing. Rejected by G2.
*   **Separate `Dev` Credential Manager targets, made by copy** (draft 1's R-10 and R-11). Rejected in draft 2: see
    R-9. It also left the seeded vault file without the envelope that opens it whenever the development vault was
    set up again.
*   **Move the data now (Option A).** Rejected by R-12.

## Open decisions

Each has the default this document proceeds on. None of the defaults deletes or overwrites anything.

| Id | Decision | Default | Affects | To undo |
|---|---|---|---|---|
| D-1 | The permanent identifier (Q1) | `casement`; `inovacc.casement` if Tauri's tools refuse one segment | the two permanent folder names, the single-instance name | before any Permanent build has run: edit one constant and one file. After: not specified here; it would be a second seeding and needs its own rules |
| D-2 | The development identifier | `dev.inovacc.casement`, as today | nothing moves | nothing to undo |
| D-3 | Who owns the data of today | Option B (R-12): it stays the Development build's and seeds the Permanent one | whether development runs keep the data, and that they keep the real vault and profiles | decide before P3b-2; after a seeding the two sets have drifted |
| D-4 | Shared Credential Manager targets, guarded by R-10 | yes; no `Dev` targets | no entry is created or written by P3b-1 | add separate targets later, with a raw copy written for it |
| D-5 | ST-45 leaves SP-D1 and P3b | yes; its set goes to the `jobs` data specification | P3b's size | put the kinds back into P3b |
| D-6 | Site profiles stay under Roaming | yes, as built | size of the roaming profile | a later copy to Local |
| D-7 | M-1 shows on Home in a Development build compiled for debugging (until 2026-12-31: in every one) | yes | one line on Home in the build of today | drop the line; `/measure` still says it |
| D-8 | P3b-2, and with it S-11 to S-13 on the real data | not started; waits for the operator | the first copy of the real folders | R-19 |

## What this document contradicts

*   The earlier umbrella design: "Every stored name uses the permanent identifier of Q1." Under R-2 the Development
    build's folders do not. The targets and labels do, in both builds.
*   The same design: "a builder's run never touches the owner's data." Under R-12 the development
    folders hold the owner's real data, before and after the seeding, and R-9 has both builds read the same two
    Credential Manager entries. The rule holds for the permanent folders only.
*   `platform-architecture.md:402`: P3b is "ST-04; the rest of the earlier job-search application's import (ST-45)". Under D-5, P3b is ST-04
    alone, in two parts.
*   The P3b brief of 2026-11-22 asked for a copy at the next start. Under R-12 and R-13 no copy happens until a
    Permanent build first runs.
