# Releases

EtchRay uses GitHub Actions to build and publish official binaries for Windows and Linux. The
repository is public, so the standard GitHub-hosted runners are **free and unlimited** for this
project. No self-hosted machine is needed.

**Prebuilt macOS downloads are temporarily paused.** GitHub-hosted macOS runners are
capacity-constrained and jobs repeatedly timed out waiting for a runner. Releases currently attach
only Windows and Linux artifacts; macOS users build locally with the Xcode command-line tools and
`sh scripts/macos-app.sh` (or package with `scripts/package.py --platform macos`). Prebuilt macOS
artifacts will be added back when GitHub capacity allows. The macOS build and packaging scripts
remain in the repository for local builds and future CI use.

## The branching model

```
your branch  ──►  release/V0_3_6  ──►  main  ──►  tag + build + release
               (work accumulates)     (the release)      (automatic)
```

Branch names follow the convention in [`CONTRIBUTING.md`](../CONTRIBUTING.md): `feature/…` for new
work, `bug/…` for a fix with no tracked issue, `issue/…` (with the number) for work that addresses
a GitHub issue.

- There is **exactly one open release branch** at a time.
- Work — yours and contributors' — lands on the release branch.
- Never keep an unprefixed branch at the root: use `feature/`, `bug/`, `issue/` or
  `release/`; only `main` is a root branch.
- When the release is ready, the release branch is merged into `main`. **That merge is the
  release.**
- Afterwards the next release branch is created from the updated `main`, and the old one deleted.

`main` is protected by a ruleset that requires a pull request, so nothing reaches it except a
release pull request.

## What runs when

### Pull requests into a release branch

**No automation.** A pull request into `release/V0_3_6` only adds commits to that branch; nothing
builds, tests or publishes. Review it and run the checks yourself before merging:

```bash
cargo test --workspace
cargo clippy --workspace --all-targets
```

### The release pull request (release branch → `main`)

The only pull request into `main` is the release one. `.github/workflows/pull-request.yml` builds
it for Windows and Linux and runs `cargo test --workspace --locked` on Linux. A green run here is the pre-release check.

### Merging into `main`

The push to `main` starts `.github/workflows/release.yml`, which:

1. reads the version from `Cargo.toml` — the release pull request already bumped it;
2. tags the merged commit `v<version>`, and **fails if that tag already exists** on a fresh run,
   which catches a forgotten version bump;
3. builds and packages Windows and Linux (including a single-file Flatpak bundle);
4. publishes a GitHub release with the archives and `SHA256SUMS.txt`.

The workflow never commits to `main`. It only pushes the tag, and tags are not covered by the
ruleset — so `main` needs **no bypass actors**, and "no direct commits to main" stays absolute.

## Preparing a release

On the release branch, before opening the release pull request:

```bash
python3 scripts/bump_version.py minor       # or patch / major
# Recapture the version-bearing screenshots listed in docs/manual/assets/screenshot-versions.json
# following docs/IMAGE-GUIDE.md, then update its "captured_for" value to the new version.
WEASYPRINT=weasyprint sh scripts/build-manual.sh
python3 scripts/build-site-manual.py
python3 scripts/check-docs.py
```

`scripts/bump_version.py` updates the workspace version in `Cargo.toml`, every matching package in
`Cargo.lock`, and adds a dated entry at the top of `CHANGELOG.md`. Replace the generated changelog
placeholder with the release notes, refresh the manual screenshots and index (`docs/IMAGE-GUIDE.md`),
rebuild the PDF and website manual, and fill the release/PR notes under `docs/release-notes/` and
`docs/pr-notes/`. Version-bearing screenshots must be recaptured after the bump and
`docs/manual/assets/screenshot-versions.json` updated to the new version before the release PR;
`scripts/check-docs.py` fails while the manifest and `Cargo.toml` disagree, and the Linux build step
runs it. Stale screenshots are a release blocker, not something to note and waive in the PR. Then
commit those changes together with the rebuilt PDF:

```bash
git add Cargo.toml Cargo.lock CHANGELOG.md docs/manual/EtchRay-User-Manual.pdf
```

The manual uses `{{VERSION}}` placeholders filled from `Cargo.toml`, so its cover and page header
always match the release. `sh scripts/build-manual.sh` needs WeasyPrint
(<https://weasyprint.org/>); a throwaway virtualenv is the least surprising way to get it.

**The branch name should match the bump.** A `patch` bump on `release/V0_3_6` publishes
`0.3.6`; a `minor` bump would publish `0.4.0` under the `0.3.6` name, so rename the branch or use
the matching bump.

## After the release

1. Wait for the release workflow to finish, so the tag and release exist.
2. Create the next release branch from the updated `main`.
3. Delete the old release branch.

Cutting the next branch before the release finishes leaves it without the tag's commit.

## Re-running, and publishing by hand

Run **Actions → Release → Run workflow**, or use **Re-run all jobs** / **Re-run failed jobs** on
the original run. A manual run publishes whatever is on `main`; if the tag already exists it is
reused, so this is the retry path rather than a second release.

## Skipping a release

If a merge to `main` must not publish a release, put `[skip release]` in the merge commit message.
GitHub's squash-merge title becomes the commit message, so adding it to the pull request title
also works. Given the branch model this should be rare — a docs-only fix belongs on a release
branch.

## Repository settings

- **Actions:** enabled (the default).
- **Workflow permissions:** Settings → Actions → General → Workflow permissions must allow
  **Read and write permissions**, because the release job pushes a tag and creates a release.
- **Ruleset on `main`:** requires a pull request, blocks deletion and non-fast-forward pushes.
  No bypass actors are needed, because no workflow commits to `main`. Adding one (for example
  "Repository admin") would silently re-allow direct pushes for that role.
  - If the ruleset enables **"Require extra approval for unattributed changes"**, a commit whose
    author email is not linked to a GitHub account will ask for an approval nobody can give when
    you are the only maintainer. Leave it off, or make sure your commits use your GitHub email.
- **Fork pull requests:** builds still run, but they have read-only tokens and cannot publish a
  release. Releases are only created from the base repository.

## Release assets

Each release contains:

| File | Contents |
|---|---|
| `EtchRay-<version>-windows-x86_64-setup.exe` | Windows installer (Inno Setup): install for the current user or all users (Program Files), shortcuts, optional `.etchray` association, uninstaller and modern EtchRay-branded wizard |
| `EtchRay-<version>-windows-x86_64.zip` | `etchray.exe`, manual PDF, README, changelog, licence, notices, build info (portable) |
| `EtchRay-<version>-linux-x86_64.tar.gz` | `etchray`, manual PDF, README, changelog, licence, notices, build info |
| `EtchRay-<version>-linux-x86_64.deb` | Debian/Ubuntu package: `/usr/bin/etchray`, application-menu entry, desktop shortcut for the installing user, icons and documentation |
| `EtchRay-<version>-linux-x86_64.AppImage` | Portable AppImage with desktop file, icons and documentation |
| `EtchRay-<version>-linux-x86_64.flatpak` | Single-file Flatpak bundle built from `packaging/flatpak/com.etchray.EtchRay.yml` (Freedesktop 26.08 runtime); install with `flatpak install --user ./EtchRay-<version>-linux-x86_64.flatpak` |
| `EtchRayFarm-<version>-linux-x86_64.tar.gz` | EtchRay Farm server, built web console, Docker/Caddy files, setup docs, README, changelog, licence and notices |
| `SHA256SUMS.txt` | checksums for the archives |

The Windows installer is compiled in the release workflow with Inno Setup (`scripts/windows-installer.py` wrapping the Windows zip) and is listed in `SHA256SUMS.txt` with the other assets.

The Flatpak bundle is built in a separate Ubuntu 24.04 job from `packaging/flatpak/com.etchray.EtchRay.yml` using the Freedesktop 26.08 runtime/SDK with the `rust-stable` and `llvm22` extensions. Its Rust dependencies are vendored in `packaging/flatpak/cargo-sources.json`; if `Cargo.lock` changes, regenerate that file with `flatpak-cargo-generator.py Cargo.lock -o packaging/flatpak/cargo-sources.json` before the release (and before submitting the manifest to Flathub).

Windows binaries are not code-signed, so Windows SmartScreen may ask for confirmation the first
time. This is expected for an unsigned build. macOS is not attached to releases for now: build
locally with `sh scripts/macos-app.sh`; the local app is ad-hoc signed but not notarised, so
Gatekeeper may ask for confirmation the first time it is opened. Prebuilt macOS downloads will
return when GitHub-hosted macOS capacity allows.

## Failure and re-runs

If the release fails, re-run the failed workflow. The tag step reuses an existing `v<version>` tag
on a re-run, so a retry publishes the same version rather than failing again. If it fails before
the tag is pushed, the re-run creates it.

The build logs are in the Actions tab.

## Version bumping locally

```bash
python3 scripts/bump_version.py patch     # 0.2.1 -> 0.2.2
python3 scripts/bump_version.py minor     # 0.2.1 -> 0.3.0
python3 scripts/bump_version.py major     # 0.2.1 -> 1.0.0
python3 scripts/bump_version.py --dry-run patch
```

## Local packaging

The same packaging script is used on every platform:

```bash
python3 scripts/package.py --platform linux   --version 0.2.2 --binary target/release/etchray
python3 scripts/package.py --platform windows --version 0.2.2 --binary target/release/etchray.exe
python3 scripts/package.py --platform macos   --version 0.2.2 --app target/release/EtchRay.app
```

Archives are written to `dist/`.
