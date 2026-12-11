# Releasing Casement
<!-- rev:001 (RFC 3339) 2026-12-11T09:40:00Z -->

For maintainers. **A release is built and published only by GitHub Actions**, and its files live only on GitHub. No release file is built on a person's machine and uploaded.

1. On a branch: set the new version in `src-tauri/tauri.conf.json`, `package.json`, `src-tauri/Cargo.toml` and the `casement` entry of `Cargo.lock`. Write `release-notes/v<version>.md`. Merge the pull request.
2. Push the tag `v<version>` on that merge commit. The workflow `.github/workflows/release.yml` builds the signed installer, the portable zip, `latest.json` and the `.sha256` files, and publishes them as the release `v<version>`.
3. Started by hand (`workflow_dispatch`), the workflow builds the same files as a run artifact and publishes only when `publish` is set.

The workflow needs two repository secrets, published from the owner's credential store: `TAURI_SIGNING_PRIVATE_KEY_CASEMENT` (the updater signing key; its public half is in `src-tauri/tauri.conf.json`) and `RELEASES_REPO_TOKEN` (reads the private submodules and git dependency, and publishes the release). `LEAK_TERMS` is optional.

## What the workflow runs

Each build step is a Task command of `Taskfile.yml`:

1. `task package` builds the signed installer `Casement_<version>_x64-setup.exe` and its `.sig`. It carries `casement-worker.exe` and the four FFmpeg libraries `casement.exe` loads (`avutil-61`, `avcodec-63`, `avformat-63`, `swresample-7`, from the FFmpeg 9.0.2 shared build in `FFMPEG_DIR`).
2. `task package:portable VERSION=<version>` zips the same files as `Casement_<version>_windows_x64-portable.zip`.
3. `task package:manifest VERSION=<version>` writes `latest.json`. The application's `casement release-manifest` mode composes it.
4. `task package:checksums VERSION=<version>` writes the `.sha256` beside the installer and the portable zip.

Installed copies read `https://github.com/inovacc/casement/releases/latest/download/latest.json` to find a newer version.
