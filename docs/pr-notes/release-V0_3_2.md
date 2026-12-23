# PR notes — Release EtchRay 0.3.2

**Proposed title:** `Release EtchRay 0.3.2`  
**Compare:** `release/V0_3_2` → `main` (release pull request)

## Target branch

- [x] This release pull request targets `main` from `release/V0_3_2`. Ordinary feature/bug pull
      requests target `release/V0_3_2`, never `main`.

## What this changes

This is the EtchRay **0.3.2** release pull request. It bumps the workspace version from `0.3.1` to
`0.3.2`, fills in the 0.3.2 changelog, refreshes the manual/PDF/website and all documentation
screenshots, and adds the release notes and PR notes. It also brings the 0.3.2 changes since
`release/V0_3_1` together on the release branch:

- **Find My Laser on USB or network:** subnet/IP-range scanning, Other/GRBL/Ruida type list, port
  lists or all-ports warning, reply-validated Ruida UDP and GRBL TCP probing, and TCP network
  G-code controller profiles (`feature/#10_find_ethernet_device`).
- **Update checks and Help menu:** startup check preference, manual Check for updates popup,
  Help guide link and renamed/moved Help → About (`feature/update_check`).
- **Live progress/ETC and live nozzle:** elapsed/total/local ETC for progress-reporting controllers,
  running-time display for Ruida/galvo, Ruida finish detection, remote remaining-time
  recalculation, GRBL/Marlin Z/A parsing and rotary-axis live head placement
  (`feature/engraving_progress`, `feature/live_nozzle_rotary_axis`).
- **Serial port picker** stays open while typing/refreshing (`feature/serial_port_picker`).
- **EtchRay Farm release bundle:** `EtchRayFarm-<version>-linux-x86_64.tar.gz` built by the Linux
  release job, Dockerfile/Compose (including Caddy HTTP/HTTPS), farm README/setup docs, farm origin
  mapping with legacy plan/job migration, controller-appropriate default origins, and the console
  import Done-button fix (`feature/create_farm_release`).
- **Rotary project settings, rotary clipping and mixed-winding fill fixes** already on the release
  branch for 0.3.2.
- **Documentation/release preparation:** version bump in `Cargo.toml`/`Cargo.lock`, detailed
  `CHANGELOG.md` 0.3.2 entry, `docs/release-notes/0.3.2.md` and this PR note, current
  `release/V0_3_2` references, `docs/IMAGE-GUIDE.md`, `scripts/check-docs.py`, refreshed
  README/manual/farm guides/PR template, recaptured screenshots, rebuilt PDF and regenerated
  `site/` manual/assets.

## Why

EtchRay 0.3.2 collects the post-0.3.1 user-facing work into a release: easier discovery of Ethernet
and Wi-Fi lasers, trustworthy job progress and local completion time, a live nozzle that follows
the real rotary axis, release update checks, and a distributable EtchRay Farm server bundle. The
documentation and screenshots were brought up to date together so the manual, README and website
describe the release users will actually receive.

## How

- Versioning uses `scripts/bump_version.py patch` (0.3.1 → 0.3.2), with manual edits to the
  generated changelog placeholder and all release docs.
- `docs/IMAGE-GUIDE.md` is now the index for every screenshot/image; all screenshots were
  recaptured from the EtchRay 0.3.2 debug build on Linux Xvfb/OpenGL with the demo sign and a GRBL
  profile. `scripts/check-docs.py` verifies image references, site asset copies, PDF copies,
  version stamps, current release branch names and image-guide coverage.
- Farm compose includes Caddy; `docker compose config -q` was checked for both base and host
  compose files. The release workflow still builds/attaches the Farm tarball alongside Windows and
  Linux desktop artifacts.
- A few clippy warnings in touched code (the rotary project helper, JobPlacement helpers, the
  network worker count and a rotary project test) were cleaned up without changing behaviour.

## Testing

Commands actually run:

- [x] `cargo test --workspace --locked` — passed (workspace tests, including 32 etchray tests and 48
      etchrayd tests)
- [x] `cargo clippy --workspace --all-targets --locked` — clean, no warnings
- [x] `npm run build` in `web/` — TypeScript check and Vite build passed
- [x] `WEASYPRINT=/tmp/opencode/weasy/bin/weasyprint sh scripts/build-manual.sh` — built
      `docs/manual/EtchRay-User-Manual.pdf` for EtchRay 0.3.2 (42 A4 pages; checked PDF metadata
      and text)
- [x] `python3 scripts/build-site-manual.py` — wrote `site/manual.html` (16 chapters), copied assets
      and PDF
- [x] `python3 scripts/check-docs.py` — `docs OK: EtchRay 0.3.2, images and website copies in sync`
- [x] `docker compose -f docker/farm-bundle/compose.yaml config -q` and the host override config
      check — passed
- [x] `cargo build --release -p etchray -p etchrayd --locked` — passed; `etchrayd 0.3.2`
- [x] `sh scripts/linux-farm.sh target/release/etchrayd web/dist` — produced the local
      `EtchRayFarm-0.3.2-linux-x86_64.tar.gz` bundle

Verified on: Linux (Ubuntu 26.04 dev host, Xvfb software OpenGL for screenshots; Docker Compose for
config checks).

Hardware, if a laser was involved: **none connected during release preparation.** Network
discovery/TCP probing, live progress/ETC and farm controller drivers were exercised through unit
tests and simulated/recorded replies; the new network scan and live progress/ETC should still be
confirmed on physical controllers on the user's own LAN before relying on them. Screenshots were
inspected after capture, and the PDF/site generator output was checked.

Not tested: physical Ruida/GRBL/galvo/LP2 hardware for the new network discovery and progress
features; Windows build/run in this environment; macOS (CI temporarily disabled); live GitHub
release workflow was not triggered from this local branch.

## Screenshots / samples

Updated and checked:

- `docs/manual/assets/find-my-laser-network.png` (new network finder screen)
- `docs/manual/assets/workspace-annotated.png`, `devices-dialog.png`,
  `settings-origin-fonts.png`, `art-panel.png`, `cut-settings-dialog.png`,
  `test-patterns-dialog.png`, `preview.png`, `rotary-workspace.png`, `rotary-preview.png`,
  `about-dialog.png`
- `assets/screenshots/` copies used by README, including `find-my-laser-network.png`
- `site/assets/` generated copies and `site/manual.html` at version 0.3.2
- `docs/IMAGE-GUIDE.md` documents every image and the refresh recipe

## Merge conflicts

- [x] `release/V0_3_2` contains the 0.3.2 work and is ready to compare with `main`; `main` is an
      ancestor of the release branch (no rebase/conflict resolution was needed locally).

## Housekeeping

- [x] Version bumped on the release branch for the release PR (per `docs/RELEASING.md`).
- [x] Generated manual PDF and website manual were regenerated with the scripts and checked;
      screenshots were recaptured from EtchRay 0.3.2 and the new image guide was updated.
- [x] GPL notices and BurnCraft credit are intact.
- [ ] Not pushed/opened as a PR from this session — submit the release branch and use this file as
      the PR description.
