# PR notes — Release EtchRay 0.3.3

**Proposed title:** `Release EtchRay 0.3.3`  
**Compare:** `release/V0_3_3` → `main` (release pull request)

## Target branch

- [x] This release pull request targets `main` from `release/V0_3_3`. Ordinary feature/bug pull
      requests target `release/V0_3_3`, never `main`.

## What this changes

This is the EtchRay **0.3.3** release pull request. It bumps the workspace version from `0.3.2` to
`0.3.3`, fills in the 0.3.3 changelog, refreshes the manual/PDF/website and documentation
screenshots, and adds the release notes and PR notes. It brings together the 0.3.3 work since
`release/V0_3_2`:

- **BSL / SeaCAD DBK2JP galvo support:** vendored CtrlBSL by gamerpaddy (WTFPL) as `crates/er-bsl`;
  new BSL backend in `er-galvo`, board selection/auto-detection, streaming jobs, red-light framing,
  Stop handling and documentation/credit (`feature/bsl_galvo`).
- **K40 / Lihuiyu M2 Nano support:** adapted Tlaku Lihuiyu driver (MIT) as `crates/er-k40`,
  `er-k40-core` and `er-k40-i18n`, with CH341 USB transport over rusb, desktop/farm integration,
  homing/jogging/framing, streamed jobs, pause/resume/stop and documentation/credit
  (`feature/k40_lihuiyu`).
- **Galvo EZCad2 timeout fix (#12):** send the identity correction table's `WRITE_COR_LINE`
  commands without waiting for replies (`bug/#12_galvo_timeout`).
- **macOS universal CI and release artifacts:** native Apple Silicon/Intel builds, lipo universal
  merge, app bundle, ad-hoc signing/verification, minimum macOS check, `--version` smoke test,
  universal zip and DMG, release workflow and docs updates (`feature/macos_ci`).
- **Release/process documentation:** branch policy records branching from the current release
  branch.

## Why

EtchRay 0.3.3 widens the supported hardware to cheaper BSL galvo boards and the very common K40 /
Lihuiyu M2 Nano lasers, fixes the EZCad2 connection timeout reported in issue #12, and restores
prebuilt macOS downloads for Apple silicon and Intel users.

## How

- Versioning uses `scripts/bump_version.py patch` (0.3.2 → 0.3.3), with manual edits to the
  generated changelog placeholder, release notes, PR notes and documentation version references.
- The macOS workflow builds native binaries on `macos-15` and `macos-15-intel`, merges them with
  `lipo`, checks the minimum macOS version with `scripts/check-macos-minos.sh`, ad-hoc signs and
  verifies the app bundle, and packages a universal zip and DMG.
- BSL and K40 drivers include offline/fake-transport tests and are credited in `NOTICE` and their
  crate READMEs.

## Testing

Commands actually run:

- [x] `cargo test --workspace --locked` — passed
- [x] `cargo clippy --workspace --all-targets --locked` — clean, no warnings
- [x] `cargo build --release -p etchray -p etchrayd --locked` — passed; both report `0.3.3`
- [x] `npm run build` in `web/` — TypeScript check and Vite build passed
- [x] `WEASYPRINT=/tmp/opencode/weasy/bin/weasyprint sh scripts/build-manual.sh` — rebuilt
      `docs/manual/EtchRay-User-Manual.pdf` for EtchRay 0.3.3 (41 A4 pages; checked PDF metadata
      and text)
- [x] `python3 scripts/build-site-manual.py` — regenerated `site/manual.html` (16 chapters), assets
      and PDF copy
- [x] `python3 scripts/check-docs.py` — `docs OK: EtchRay 0.3.3, images and website copies in sync`
- [x] `cargo run -q -p etchray -- --version` — prints `EtchRay 0.3.3`
- [x] `docker compose -f docker/farm-bundle/compose.yaml config -q` and the host override —
      passed
- [x] `sh scripts/linux-farm.sh target/release/etchrayd web/dist` — produced the local
      `EtchRayFarm-0.3.3-linux-x86_64.tar.gz` bundle

Verified on: Linux (Ubuntu dev host; Xvfb/OpenGL for screenshots).

Hardware, if a laser was involved: **none connected during release preparation.** BSL, K40 and
EZCad2 galvo drivers were exercised through unit tests and simulated/fake transports only. BSL and
K40 support still needs real hardware validation by testers; the macOS GitHub Actions workflow
was not triggered from this local branch.

## Screenshots / samples

Updated and checked:

- Refreshed version-bearing captures for EtchRay 0.3.3: `docs/manual/assets/workspace-annotated.png`,
  `assets/screenshots/main-window.png`, `docs/manual/assets/rotary-workspace.png` (and its
  `assets/screenshots/` copy), and `docs/manual/assets/about-dialog.png`. Dialog-only captures with
  no visible version remain unchanged from 0.3.2 and are described as such in `docs/IMAGE-GUIDE.md`.
- Regenerated `site/assets/`, `site/manual.html` and `site/EtchRay-User-Manual.pdf` at version
  0.3.3.
- Updated `docs/IMAGE-GUIDE.md`, `docs/manual/README.md`, `README.md`, `site/index.html` and the
  manual source with K40/BSL/macOS details.

## Merge conflicts

- [x] `release/V0_3_3` contains the 0.3.3 work and is ready to compare with `main`; `main` is an
      ancestor of the release branch locally.

## Housekeeping

- [x] Version bumped on the release branch for the release PR (per `docs/RELEASING.md`).
- [x] Generated manual PDF and website manual regenerated with the scripts and checked;
      screenshots refreshed from EtchRay 0.3.3.
- [x] GPL notices and BurnCraft credit are intact; new driver credits added to `NOTICE`/README.
- [ ] Not pushed/opened as a PR from this session — submit the release branch and use this file as
      the PR description.
