# Casement

Casement is a Windows desktop workspace for web apps. It gives each app its own WebView/profile and puts Lumi beside the active page.

## Current shape

- Tauri 2 shell with a Rust workspace and React/Vite frontend.
- Lumi is the in-app assistant and tool coordinator.
- The `jobs` domain, brought from an earlier job-search application, is the only brought-over domain registered with Lumi so far. The Job Search app can read saved postings and LinkedIn job listings through its domain runtime and guarded `linkedin-jobs` page pack.
- The Instagram and browser domains, brought from earlier applications, are not yet integrated as Lumi domains. Instagram has a Casement tile, but its reader/pack contract is not wired into the shell.
- Gmail API search, message reads, and `/mail sync [all]` are implemented for a mailbox connected through Google OAuth. The all-mail command reads a provider inventory into Casement's local archive; account connection and inventory completion are specific to each machine and run.

The ordered delivery plan is [the backlog](docs/BACKLOG.md); architecture is described in [platform-architecture](docs/designs/platform-architecture.md).

## Develop

The repository uses [Task](https://taskfile.dev) as its one command runner. From the repository root on Windows:

- `task --list` shows every command.
- `task ui:install` installs the frontend dependencies.
- `task ui:dev` serves the frontend (keeps running); `task run` builds and starts the desktop application beside it, or `task run:dev` runs both together with reload.
- `task test`, `task lint` and `task check` (format check, lint and tests) verify the code.

A command completing is not an acceptance of the app; use the running interface for behavior checks.

## Platform

Windows first; other operating systems are deferred.

## Building from a public clone

The app depends on private submodules (inovacc-shared/specs, safe, masterkey, peers, google, and others) and a private git dependency; without access a public clone cannot build the desktop app. The crates under crates/, contracts/, domains/, stores/ and worker build on their own.


## Earlier applications and base

Casement brings together three earlier applications (job search, Instagram, browser). The app list and their current domain/pack connections live in `src-tauri/src/apps.rs`; Lumi's domain tool registry lives in `src-tauri/src/registry.rs`. The Lumi web panel is consumed from the `shared/specs` submodule.

Casement is licensed under BSD 3-Clause; see [LICENSE](LICENSE).

## Install

Download the latest version from the [releases page](https://github.com/inovacc/casement/releases/latest):

- `Casement_<version>_x64-setup.exe` installs Casement for the current user.
- `Casement_<version>_windows_x64-portable.zip` runs without installing: unpack it and start `casement.exe`.

Each file has a `.sha256` beside it to check the download. An installed Casement looks for a newer version by itself.

How a release is made is in [docs/RELEASING.md](docs/RELEASING.md).
