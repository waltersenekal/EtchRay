# PR notes — Release EtchRay 0.3.5

**Proposed title:** `Release EtchRay 0.3.5`  
**Compare:** `release/V0_3_5` → `main` (release pull request)

## Target branch

- [x] This release pull request targets `main` from `release/V0_3_5`. Ordinary feature/bug pull
      requests target `release/V0_3_5`, never `main`.

## What this changes

This is the EtchRay **0.3.5** release pull request. It bumps the workspace version from `0.3.4` to
`0.3.5`, fills in the 0.3.5 changelog, updates documentation/manual/website version and branch
references, and adds the release notes and PR notes. It brings together the 0.3.5 work since
`release/V0_3_4`:

- **macOS release jobs temporarily removed:** `.github/workflows/build.yml` now builds Windows and
  Linux only; prebuilt macOS app/DMG downloads are paused while GitHub-hosted macOS runners are
  capacity-constrained. Users build locally with `sh scripts/macos-app.sh`; downloads will return
  when GitHub capacity allows.
- **Node 24 action pins:** merged `bug/ci_node24_actions`, updating checkout/setup/artifact/Pages/
  release actions to Node 24 majors to remove Node.js 20 deprecation warnings.

## Why

GitHub-hosted macOS runner acquisition remained unreliable, causing release jobs to wait and time
out. Publishing Windows and Linux promptly keeps releases working, while macOS users have a
documented local build path until prebuilt macOS downloads can be restored.

## How

- Versioning uses `scripts/bump_version.py patch` (0.3.4 → 0.3.5), with manual changelog, release
  notes, PR notes and documentation updates.
- Removed the `macos-universal` job from `.github/workflows/build.yml` and removed macOS download
  claims from `.github/workflows/release.yml`, README, manual, website and release docs.
- Updated all GitHub Actions pins to Node 24-compatible major versions.

## Testing

Commands actually run:

- [x] `cargo test --workspace --locked` — passed
- [x] `cargo build --release -p etchray -p etchrayd --locked` — passed
- [x] `cargo run -q -p etchray -- --version` — prints `EtchRay 0.3.5`
- [x] `npm run build` in `web/` — TypeScript check and Vite build passed
- [x] `python3 scripts/check-docs.py` — `docs OK: EtchRay 0.3.5, images and website copies in sync`
- [x] Workflow YAML parsed locally for all `.github/workflows/*.yml`
- [ ] Windows/Linux PR build run — required to exercise the changed build workflow and action pins
- [ ] Release workflow run — required to exercise `release.yml` action pins on the next release

Verified on: Linux (Ubuntu dev host).

Hardware: **none connected.** Moshiboard, Newly and M3 PWM drivers remain simulated/emulator-tested
and need real hardware validation. The macOS local-build instructions use the existing
`scripts/macos-app.sh`; no prebuilt macOS artifact is produced by this release.

## Screenshots / samples

- Existing screenshots remain from the 0.3.3 UI and are documented as such in `docs/IMAGE-GUIDE.md`;
  documentation text was updated for local macOS builds and the 0.3.5 release branch.
- Manual PDF and website manual rebuilt with the release scripts.

## Merge conflicts

- [x] `release/V0_3_5` contains the 0.3.5 work and is ready to compare with `main`; `main` is an
      ancestor of the release branch locally.

## Housekeeping

- [x] Version bumped on the release branch for the release PR (per `docs/RELEASING.md`).
- [x] GPL notices and BurnCraft credit intact; driver credits remain in `NOTICE`/README.
- [x] Manual PDF/website manual regenerated and checked after final docs edits.
- [ ] Not pushed/opened as a PR from this session — submit the release branch and use this file as
      the PR description.
