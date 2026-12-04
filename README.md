# VibeVersion (vv)

VibeVersion saves and restores project versions as self-contained ZIP archives outside the project. It does not require Git or write snapshot contents back into the project.

## Install and update

[GitHub Releases](https://github.com/v-cli/VibeVersion/releases) carries signed managed packages for Linux GNU x64 (`.tar.gz`, built and tested on Ubuntu 22.04) and Windows MSVC x64 (`.zip`, tested on Windows Server 2022). Both include `vv` and `vibeversion`. Verification and managed operations use Python 3.9+ and a recent GitHub CLI (`gh`); no Rust toolchain is required to install a release. The signature is GitHub Actions build provenance, not Windows code signing.

1. Download the archive for your platform, `release.json` and `release.json.sigstore.json` into one directory. Obtain the tag's full commit SHA independently from the GitHub repository, not the downloaded manifest.
2. From a trusted tag checkout, verify that directory **before extracting or running anything**: `python3 scripts/release.py verify ./bundle --managed --target x86_64-unknown-linux-gnu --version <version> --commit <full-sha>`. On Windows use `python` and target `x86_64-pc-windows-msvc`.
3. Extract the verified archive to a separate temporary directory. Run its `vv` (Windows: `vv.exe`) with `update --install-root <new-user-owned-directory> --from <bundle-directory> --to <version> --commit <full-sha> --yes`. Add the new root's `bin` directory to your user PATH, or run from it directly. To uninstall, remove that root and its PATH entry; your project files and snapshots are stored separately.

`vv update --check` only queries the official release list; `vv update --online --yes` verifies and upgrades an active managed installation. `vv update --rollback --yes` restores the previous version without contacting GitHub. Ordinary startup does not check for updates. Alpha installs use the preview channel; a GitHub Latest badge does not make an alpha eligible for stable clients. Source builds and manually copied binaries are not silently taken over.

For source development, `cargo build --release --locked --bins` uses the tracked lockfile and a fixed commit from the official `vibe-core` repository. This is not a crates.io release.

## Save and restore

```sh
vv init
vv save --message "Before the upgrade"
vv list
vv restore <version> --dir ../restored-project
```

`vv snap` uses the same workflow as `vv save`. Saving previews the selected scope before confirmation. For unattended local use, explicitly approve the scope and supply a message and `--no-hooks` to prevent AI message generation and hooks:

```sh
vv save --message "Local backup" --no-hooks --yes
```

Without an explicit message, configured AI may receive filenames and a change summary. Without `--dir`, restore creates a sibling directory named `<project>_restored_<version>`. Restore accepts only a new or empty directory, checks the archive contents before publishing the output, and does not merge, overwrite files, execute hooks, or install dependencies. A standalone archive can be restored without the original project or index:

```sh
vv restore --archive <archive.zip> --dir ../restored-project
```

## Where versions live

Each project has its own `<name>--<UUID>` directory under the external archive root, which defaults to `Documents/VibeVersions`. To override it, set `VV_ARCHIVE_ROOT`, the project archive setting, or the global archive setting, in that order. The archive root cannot be inside the project. Changing this setting does not move existing archives.

- `.v-cli/vv/project.json` identifies the project. Keep it when moving or renaming a project. A copy with the same ID shares the same archive history; for a separate history, remove the metadata from the **copy** before initializing it.
- `index.json` is a rebuildable cache. The ZIP is the source of truth and contains `manifest.json` and `files/`, including file sizes, SHA-256 digests, and executable markers.
- A successful save writes the version to the project's `VERSION`. An explicit `--tag` selects the version; otherwise the tool uses `VERSION` or generates a `YYYY.MM.DD.NN` tag. Date tags increment within a day; custom tags are not automatically bumped.
- Saving publishes a verified ZIP before updating the index and local `VERSION`. If a later step fails, the existing ZIP can still be recovered; inspect the result before trying another save.

```sh
vv list --rescan                 # Rebuild the index from ZIP manifests
vv projects                     # Discover archived projects
vv list --store <project-store> --rescan
vv delete v1.0.0                 # Remove one local archive after confirmation
vv clean --keep 10               # Keep the ten newest local versions
```

`vv list` reports availability, not full integrity. Archiving honors `.v-cli-ignore` and does not capture Git history, symlinks, empty directories, ACLs, or extended attributes. Old `versions.json` and directory snapshots are not migrated automatically. Archives are full copies, not increments, and are not encrypted. SHA-256 detects inconsistent content but does not authenticate the source.

## Optional cloud copies and hooks

The tool can copy completed archives into a configured local cloud sync folder. A successful copy does not prove that the cloud provider finished uploading it, and deleting a local archive does not explicitly delete an independent copy. Check whether your system already redirects Documents into cloud storage.

An optional `after-save` hook runs after the local archive is published; `--no-hooks` disables it. `VV_SNAPSHOT_PATH` and `VV_ARCHIVE_PATH` identify the ZIP, `VV_SNAPSHOT_FORMAT` is `zip`, and `VV_SNAPSHOTS_DIR` identifies the external project store. Restore does not automatically run `after-restore` hooks.

## License

Apache-2.0. See [LICENSE](LICENSE).
