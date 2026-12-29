# PR notes — Release EtchRay 0.3.7

**Proposed title:** `Release EtchRay 0.3.7`  
**Compare:** `release/V0_3_7` → `main` (release pull request)

## Target branch

- [x] This release pull request targets `main` from `release/V0_3_7`. Ordinary feature/bug pull
      requests target `release/V0_3_7`, never `main`.

## What this changes

This is the EtchRay **0.3.7** release pull request. It bumps the workspace version from `0.3.6` to
`0.3.7`, fills in the 0.3.7 changelog, updates the manual/PDF/website and screenshots, and adds the
release notes and PR notes. It brings together the 0.3.7 work since `release/V0_3_6`:

- **LightBurn-style Material Test (`feature/material_test_presets`):** Cut Test and Engrave Test
  tabs with independent sweeps over speed, power, passes and interval, six cell shapes, scan-line /
  contour / image engraving, heading, labels, axis names, mark/cut borders, live preview and saved
  named presets per tab with Save as, Rename, Delete, Export, Export all and Import.
- **Text settings and Laser panel cleanup (`feature/property_bar_laser_cleanup`):** text options
  moved to the Shape tab when text is selected or the Text tool is active; Laser panel ordered by
  task with clearer labels (`Position X/Y`, `Burn selected shapes only`, `Layers`).
- **Tooltip clearing (`bug/tooltip_cursor_clearance`):** tooltips are offset from the mouse pointer.
- **Flatpak release bundle (`feature/flatpak_release_bundle`):** single-file Flatpak built from the
  Freedesktop 26.08 runtime and wired into the release workflow; app ID changed to
  `com.etchray.EtchRay`; Flatpak builds skip self-update and user desktop-entry installs.
- **EtchRay Farm Docker image (`feature/#6_docker_ghcr_image`):** publish
  `ghcr.io/waltersenekal/etchray-farm:<version>` and `:latest`; `docker/compose.published.yaml` and
  farm docs for the published image.
- **Windows symbol icons (`bug/#26_bad_icons`):** bundle monochrome emoji fonts; consistent Home
  symbol in the jog panel.
- **Discussion link update from 0.3.6 (`73cd6c3f`):** README points to the announcements category.
- **Material Test recovery fix:** discarding changes while closing no longer recreates the
  recovery backup.

## Why

This release makes material calibration faster and repeatable with saved LightBurn-style tests,
tidies the workspace by moving text options into the Shape tab and ordering the Laser panel by
task, adds a sandboxed Linux Flatpak release artifact and a published Farm Docker image, and fixes
Windows icon glyph rendering and recovery backup cleanup.

## How

- Versioning uses `scripts/bump_version.py patch` (0.3.6 → 0.3.7), with manual changelog, release
  notes, PR notes and documentation updates.
- Material Test uses the new preset library persisted in app storage and in settings export/import;
  the old window remains as Material Test Old.
- The Flatpak manifest is `packaging/flatpak/com.etchray.EtchRay.yml` with vendored crate sources in
  `packaging/flatpak/cargo-sources.json`; the release workflow has a separate Ubuntu 24.04 Flatpak
  job and attaches `EtchRay-<version>-linux-x86_64.flatpak`.
- Screenshots were recaptured from the 0.3.7 build with the demo sign and GRBL Falcon A1 profile;
  the manual PDF and site manual were rebuilt with the release scripts.

## Testing

Commands actually run:

- [x] `cargo test --workspace --locked` — passed
- [x] `cargo clippy --workspace --all-targets --locked` — exited 0 (warnings only)
- [x] `cargo build --release -p etchray -p etchrayd --locked` — passed; version reports `0.3.7`
- [x] Flatpak bundle built locally from the 0.3.7 source and installed/launched in the sandbox
- [x] `WEASYPRINT=/tmp/opencode/weasy/bin/weasyprint sh scripts/build-manual.sh` — rebuilt
      `docs/manual/EtchRay-User-Manual.pdf` for EtchRay 0.3.7
- [x] `python3 scripts/build-site-manual.py` — regenerated `site/manual.html` and assets
- [x] `python3 scripts/check-docs.py` — passed for EtchRay 0.3.7
- [ ] Windows/Linux GitHub Actions PR build and release workflow — not triggered from this local
      release branch (there is no `gh` CLI on the dev box)

Verified on: Linux (Ubuntu dev host; Xvfb/OpenGL for screenshots).

Hardware, if a laser was involved: **none connected during release preparation.** Machine-control
paths were exercised through unit tests and simulation.

## Screenshots / samples

Updated and checked:

- Version-bearing captures refreshed for EtchRay 0.3.7: `assets/screenshots/main-window.png`,
  `assets/screenshots/rotary-workspace.png`, `docs/manual/assets/workspace-annotated.png`,
  `docs/manual/assets/rotary-workspace.png`, `docs/manual/assets/about-dialog.png`.
- `docs/manual/assets/test-patterns-dialog.png` already refreshed for the new Material Test and
  copied to the site.
- `docs/manual/assets/screenshot-versions.json` updated to `captured_for: 0.3.7`.
- `docs/IMAGE-GUIDE.md`, `site/assets/`, `site/manual.html` and `site/EtchRay-User-Manual.pdf`
  regenerated for 0.3.7.

## Merge conflicts

- [x] `release/V0_3_7` contains the 0.3.7 work; no conflicts remain locally.

## Housekeeping

- [x] Version bumped on the release branch for the release PR (per `docs/RELEASING.md`).
- [x] Generated manual PDF and website manual regenerated with the scripts and checked;
      version-bearing screenshots recaptured from EtchRay 0.3.7.
- [x] GPL notices and BurnCraft credit are intact; DeepSeek credit remains in About and notices.
- [ ] Not pushed/opened as a PR from this session — submit the release branch and use this file as
      the PR description.
