# PR notes — Release EtchRay 0.3.4

**Proposed title:** `Release EtchRay 0.3.4`  
**Compare:** `release/V0_3_4` → `main` (release pull request)

## Target branch

- [x] This release pull request targets `main` from `release/V0_3_4`. Ordinary feature/bug pull
      requests target `release/V0_3_4`, never `main`.

## What this changes

This is the EtchRay **0.3.4** release pull request. It bumps the workspace version from `0.3.3` to
`0.3.4`, fills in the 0.3.4 changelog, updates documentation/manual/website version and branch
references, and adds the release notes and PR notes. It brings together the 0.3.4 work since
`release/V0_3_3`:

- **Moshiboard MS10105 support:** ported protocol builder and CH341 controller (`crates/er-moshi`),
  desktop/farm integration, orientation/travel settings, fake-board tests, README/NOTICE.
- **NewlyDraw / Newly support:** USB transport, HPGL command builder, controller (`crates/er-newly`),
  desktop/farm integration, settings and `.erdev` import, fake-transport tests, README/NOTICE.
- **K40 M3 Nano hardware PWM:** M2/M3 board selection, `AT1 m n` zero-padded hardware-PWM frame,
  per-layer power scaling, session/emulator tests, desktop/farm/import settings, documentation.
- **macOS CI runner pressure fix:** replaced the three macOS jobs (arm, Intel, universal) with one
  `macos-15` job that cross-compiles both targets, `lipo`s the universal binary, builds/signs the
  app, checks the minimum macOS version and packages the universal zip and DMG.

## Why

EtchRay 0.3.4 broadens hardware support to older CO₂ controllers (Moshiboard and NewlyDraw), adds
hardware PWM for M3 Nano K40 boards, and makes the macOS release build use one GitHub-hosted
runner acquisition so a missing runner does not have to be acquired three times.

## How

- Versioning uses `scripts/bump_version.py patch` (0.3.3 → 0.3.4), with manual changelog, release
  notes, PR notes and documentation updates.
- The macOS job installs both Rust targets on `macos-15`, builds `aarch64-apple-darwin` and
  `x86_64-apple-darwin`, merges with `lipo`, checks the minimum macOS version with
  `scripts/check-macos-minos.sh`, ad-hoc signs and verifies `EtchRay.app`, packages the zip and
  builds/verifies the DMG.
- The new drivers are credited in `NOTICE` and their crate READMEs; all protocol work is adapted
  from MeerK40t (MIT).

## Testing

Commands actually run:

- [x] `cargo test --workspace --locked` — passed (including Moshi, Newly and M3 PWM tests)
- [x] `cargo build --release -p etchray -p etchrayd --locked` — passed
- [x] `npm run build` in `web/` — TypeScript check and Vite build passed
- [x] `python3 scripts/check-docs.py` — `docs OK: EtchRay 0.3.4, images and website copies in sync`
- [x] `cargo run -q -p etchray -- --version` — prints `EtchRay 0.3.4`
- [x] Manual PDF (`docs/manual/EtchRay-User-Manual.pdf`) and website manual (`site/manual.html`) rebuilt with the release scripts
- [ ] macOS GitHub Actions run — required to verify cross-compiled Intel binary, app bundle and DMG

Verified on: Linux (Ubuntu dev host).

Hardware: **none connected.** Moshiboard, Newly and M3 PWM drivers were exercised through tests
against simulated/fake transports and the er-k40 emulator only. The macOS workflow was not
triggered from this local branch; a real GitHub Actions macOS run is needed to verify the
single-runner cross-compile path.

## Screenshots / samples

- Version/branch references updated in documentation and website manual.
- Existing screenshots remain from the 0.3.3 UI and are documented as such in `docs/IMAGE-GUIDE.md`;
  refreshed captures should be taken when the UI is next visually captured.

## Merge conflicts

- [x] `release/V0_3_4` contains the 0.3.4 work and is ready to compare with `main`; `main` is an
      ancestor of the release branch locally.

## Housekeeping

- [x] Version bumped on the release branch for the release PR (per `docs/RELEASING.md`).
- [x] GPL notices and BurnCraft credit intact; new driver credits added to `NOTICE`/README.
- [x] Manual PDF/website manual regenerated and checked after final docs edits.
- [ ] Not pushed/opened as a PR from this session — submit the release branch and use this file as
      the PR description.
