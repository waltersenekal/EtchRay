# PR notes — Release EtchRay 0.3.6

**Proposed title:** `Release EtchRay 0.3.6`  
**Compare:** `release/V0_3_6` → `main` (release pull request)

## Target branch

- [x] This release pull request targets `main` from `release/V0_3_6`. Ordinary feature/bug pull
      requests target `release/V0_3_6`, never `main`.

## What this changes

This is the EtchRay **0.3.6** release pull request. It bumps the workspace version from `0.3.5` to
`0.3.6`, fills in the 0.3.6 changelog, updates the manual/PDF/website and screenshots, and adds the
release notes and PR notes. It brings together the 0.3.6 work since `release/V0_3_5`:

- **Desktop and farm MCP servers (#17):** local desktop MCP endpoint with settings tab, 32
  design/machine tools, tool discovery, per-tool toggles, risk agreement, activity log and
  approval before starting/resuming a laser job; farm `POST /mcp` with API-token/session auth,
  `[mcp]` config, console settings and toggles, and `mcp.<tool>` audit trail
  (`feature/#17_mcp_server`).
- **Outline warnings and Ignore:** open lines/curves on Line layers are valid; near-closed gaps
  and unjoined outlines are detected; warnings can be ignored, saved and undone; starting with
  pending warnings lists them and asks whether to continue (`feature/outline_warnings`).
- **Layer reordering:** drag handles and right-click Move layer up/down; top-to-bottom cut order
  follows the list; order saved in `.etchray`, used by jobs, Cut Order, palette, menu and MCP
  (`feature/layer_reordering`).
- **Tabbed Settings:** General, Appearance, Backup, Remote, Farm and MCP tabs in a window anchored
  at top-left (`feature/settings_tabs`).
- **Self-install updates and Windows installer (#13):** update installation for AppImage, `.deb`,
  portable and Windows builds, plus the Inno Setup `setup.exe` release asset
  (`feature/#13_auto_updates`).
- **Other improvements and fixes already on the release branch:** Extend tool, context-menu
  Break Apart/Offset, compound path component selection, far zoom, preview clipping/start
  simulation, trim hover previews and tangent/near-touching trim fixes, SVG/DXF corner-spike
  cleanup, framing motion/speed fixes, thin-line resize fix, join-and-close for overlapping open
  lines, dependency/Rust updates, and stale-screenshot docs guard.
- **Deferred:** `bug/galvo_list_sequence` (galvo two-step pedal workflow and guided distortion
  calibration) is intentionally not part of 0.3.6 and remains on its branch for the next release.

## Why

EtchRay 0.3.6 adds optional AI-assistant access to the desktop workspace and farm while keeping
laser-start safety explicit, makes layer cutting order controllable, reduces false outline warnings
while preserving near-gap detection with Ignore and pre-start checks, tidies Settings into tabs, and
completes the self-install/Windows installer update path.

## How

- Versioning uses `scripts/bump_version.py patch` (0.3.5 → 0.3.6), with manual changelog, release
  notes, PR notes and documentation updates.
- The MCP desktop server listens on 127.0.0.1 only with a bearer token; machine tools are hidden
  until the risk agreement and start/resume require in-app approval. The farm MCP is integrated
  into the existing authenticated axum router, reuses REST operation helpers and writes detailed
  audit entries; admins control machine access and tools in the console Settings.
- Layer order is stored as an optional `layer_order` field in `.etchray` and consumed by
  `er-job::build`/`cut_order`; UI reordering is undoable.
- Outline warnings filter ignored keys inside `er-doc`; Ignore is stored in the project as
  `ignored_issues` and undoable. Start paths include pending warnings in their confirmation text.
- Screenshots were recaptured from the 0.3.6 build with the demo sign and GRBL Falcon A1 profile;
  the manual PDF and site manual were rebuilt with the release scripts.

## Testing

Commands actually run:

- [x] `cargo test --workspace --locked` — passed
- [x] `cargo clippy --workspace --all-targets --locked` — exited 0 (warnings only)
- [x] `cargo build --release -p etchray -p etchrayd --locked` — passed; version reports `0.3.6`
- [x] `cargo run -q -p etchray -- --version` — prints `EtchRay 0.3.6`
- [x] `npm run build` in `web/` — TypeScript check and Vite build passed
- [x] `WEASYPRINT=/tmp/opencode/weasy/bin/weasyprint sh scripts/build-manual.sh` — rebuilt
      `docs/manual/EtchRay-User-Manual.pdf` for EtchRay 0.3.6
- [x] `python3 scripts/build-site-manual.py` — regenerated `site/manual.html` and assets
- [x] `python3 scripts/check-docs.py` — passed for EtchRay 0.3.6
- [x] Desktop MCP endpoint smoke test against the built binary (bearer auth + `check_design`);
  MCP tool/risk-gating/approval and farm MCP behavior covered by the workspace unit tests
- [ ] Windows/Linux GitHub Actions PR build and release workflow — not triggered from this local
      release branch

Verified on: Linux (Ubuntu dev host; Xvfb/OpenGL for screenshots).

Hardware, if a laser was involved: **none connected during release preparation.** Machine-control
paths were exercised through unit tests, simulation and the MCP approval flow. `bug/galvo_list_sequence`
was left unmerged for the next release.

## Screenshots / samples

Updated and checked:

- Version-bearing captures refreshed for EtchRay 0.3.6: `assets/screenshots/main-window.png`,
  `assets/screenshots/rotary-workspace.png`, `docs/manual/assets/workspace-annotated.png`,
  `docs/manual/assets/rotary-workspace.png`, `docs/manual/assets/about-dialog.png`.
- `docs/manual/assets/settings-origin-fonts.png` (and its `assets/screenshots/` copy) refreshed
  to show the new tabbed Settings window.
- `docs/manual/assets/screenshot-versions.json` updated to `captured_for: 0.3.6`.
- `docs/IMAGE-GUIDE.md`, `site/assets/`, `site/manual.html` and `site/EtchRay-User-Manual.pdf`
  regenerated for 0.3.6.

## Merge conflicts

- [x] `release/V0_3_6` contains the 0.3.6 work and is an ancestor of the release branch; no
      conflicts remain locally. `bug/galvo_list_sequence` is intentionally not merged.

## Housekeeping

- [x] Version bumped on the release branch for the release PR (per `docs/RELEASING.md`).
- [x] Generated manual PDF and website manual regenerated with the scripts and checked;
      version-bearing screenshots recaptured from EtchRay 0.3.6.
- [x] GPL notices and BurnCraft credit are intact; DeepSeek credit remains in About and notices.
- [ ] Not pushed/opened as a PR from this session — submit the release branch and use this file as
      the PR description.
