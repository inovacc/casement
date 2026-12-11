# Releasing Casement
<!-- rev:001 (RFC 3339) 2026-12-11T09:40:00Z -->

For maintainers. A release is made by GitHub Actions, the same way as the other InovaCC desktop applications.

1. On a branch: set the new version in `src-tauri/tauri.conf.json`, `package.json`, `src-tauri/Cargo.toml` and the `casement` entry of `Cargo.lock`. Write `release-notes/v<version>.md`. Merge the pull request.
2. Push the tag `v<version>` on that merge commit. The workflow `.github/workflows/release.yml` builds the signed installer, the portable zip, `latest.json` and the `.sha256` files, and publishes them as the release `v<version>`.
3. Started by hand (`workflow_dispatch`), the workflow builds the same files as a run artifact. It publishes only when `publish` is set.

The workflow needs two repository secrets, published from the owner's credential store: `TAURI_SIGNING_PRIVATE_KEY_CASEMENT` (the updater signing key; its public half is in `src-tauri/tauri.conf.json`) and `RELEASES_REPO_TOKEN` (reads the private submodules and git dependency, and publishes the release). `LEAK_TERMS` is optional.

## The same steps on a machine

Each build step of the workflow is a Task command, run from the repository root with `CARGO_TARGET_DIR` set outside the repository. `task package` needs the signing key in `TAURI_SIGNING_PRIVATE_KEY`, put into the command's environment by the credential store without being shown.

1. `task package` builds the signed installer `Casement_<version>_x64-setup.exe` and its `.sig` under `${CARGO_TARGET_DIR}/release/bundle/nsis/`.
2. `task package:portable VERSION=<version>` zips the release build as `Casement_<version>_windows_x64-portable.zip`.
3. `task package:manifest VERSION=<version>` writes `latest.json` beside the installer. The application's `casement release-manifest` mode composes it.
4. `task package:checksums VERSION=<version>` writes the `.sha256` beside the installer and the portable zip.
5. `task release:publish VERSION=<version> NOTES_FILE=release-notes/v<version>.md` creates the release.

Installed copies read `https://github.com/inovacc/casement/releases/latest/download/latest.json` to find a newer version.
