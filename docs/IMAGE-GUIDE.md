# Image guide — manual, README and website

This is the reference for every image shipped with EtchRay's documentation and website. Read it
before spending time opening each file: it records what each image actually shows, where it is
used, and what must be refreshed when the UI or release changes.

**Last fully refreshed:** 2026-12-28 for **EtchRay 0.3.7** (`release/V0_3_7`). The version-bearing window captures, the About dialog and the rotary workspace were recaptured from 0.3.7 with the rearranged edit bar and grouped Laser panel; the Material Test dialog was refreshed for the new LightBurn-style test window. Dialog-only images with no visible version remain unchanged from earlier releases unless their UI changed.

**Version guard:** the version-bearing screenshots are listed in `docs/manual/assets/screenshot-versions.json` with the version they were captured for. When `Cargo.toml` is bumped, recapture every listed image and update `captured_for`; `python3 scripts/check-docs.py` fails while they disagree, and the Linux build/release step runs it. Do not waive stale captures in a PR or release note.

## What the screenshots show

The manual and README screenshots were captured from the real EtchRay app on Linux under
Xvfb with OpenGL (`ETCHRAY_RENDERER=gl`, `LIBGL_ALWAYS_SOFTWARE=1`). They use the demonstration sign
`docs/manual/assets/demo-sign.svg` (four layers: red cut, black engrave, cyan line, magenta fill),
a GRBL machine profile named **Falcon A1** with a 381 × 305 mm bed, BottomLeft origin and speeds in
mm/min, the **System** dark theme, **Original** colour scheme, **Machine origin** coordinates,
**Embed fonts used in saved projects** enabled and **Check for updates on startup** enabled.
The menu bar therefore shows **EtchRay 0.3.7** at the top right. The About dialog was captured from
`release/V0_3_7` at commit `2fcb1c95`; the exact build wording is expected to change with the commit,
so do not treat that hash as a fact to preserve. The About dialog also shows the DeepSeek
development-assistance credit added in 0.3.5.

## Files and what is in them

| File | Size | What it shows | Used by |
|---|---:|---|---|
| `docs/manual/assets/workspace-annotated.png` | 1500×950 | Main EtchRay 0.3.7 workspace with the demo sign on the canvas. Badges: **1** menu bar, **2** toolbar and edit bar, **3** drawing tools, **4** canvas and rulers, **5** Layers panel, **6** Laser panel, **7** right-hand ribbon tabs (Layers, Move, Console, Tips, Laser, Library, Art, Shape, Variables, Camera, History), **8** status bar. The edit bar shows only position, size, rotation and anchor fields (text options moved to the Shape tab). The layer list shows layers 01, 03, 16 and 17 with drag handles for reordering; the Laser panel is grouped by task: Devices and the machine/port pickers at the top, then Start from and Job origin, Home / Go to Origin, Frame / Frame (laser on), Frame power, Pause / Stop / Start, Burn selected shapes only, Rotary and Preview. | Manual chapter 3; website new section |
| `assets/screenshots/main-window.png` | 1500×950 | Same clean workspace capture as above without the numbered badges. Shows the demo sign, four colour layers, the Layers panel, the grouped Laser panel and the top menu (`File`, `Farm`, `Edit`, `Arrange`, `Tools`, `External Tools`, `Laser`, `View`, `Help`) with EtchRay 0.3.7. | README top image |
| `docs/manual/assets/settings-origin-fonts.png` | 536×260 | **Settings** window with tabs **General, Appearance, Backup, Remote, Farm, MCP** (General tab active): Units (Millimetres), **Count X and Y from → Machine origin**, grid spacing 10 mm, snapping, rulers, **Embed fonts used in saved projects** checked, **Check for updates on startup** checked. The window is anchored at its top-left and shrinks/grows down and right when tabs change. | Manual chapter 3 |
| `docs/manual/assets/devices-dialog.png` | 476×269 | **Devices** window on a fresh install: “No machines yet.” with Find My Laser, Create Manually, Import…, disabled Edit/Duplicate/Remove/Export…/Export All…/Export Selected…. | Manual chapter 4 |
| `docs/manual/assets/find-my-laser-network.png` | 576×296 | **Find My Laser → Network** form: Entire network selected, detected local network `192.168.0.0/16 — 192.168.0.1 to 192.168.255.254 (65533 addresses, this computer: 192.168.1.6)`, Type **Other**, Ports `22,23,1024-1066`, Search all ports (1–65535) unchecked, explanatory text, Close/Back/Search buttons. | Manual chapter 4; README new-in-release; website new section |
| `docs/manual/assets/art-panel.png` | 421×405 | **Art** tab in the right-hand panel: Shapes → Square, size 60.00 mm, with Plain, Rounded, Round, Very round, Cushion, Scalloped, Fine scallop, Wavy, Zigzag, Pinked, Stamp and Ticket shape thumbnails. | Manual chapter 6 |
| `docs/manual/assets/cut-settings-dialog.png` | 664×305 | **Cut Settings Editor: 01** in Line mode: speed 6000 mm/min, max power 20 %, min power 10 %, passes 1, air assist on, frequency 30 kHz, perforation off (cut 3.00 mm, skip 1.00 mm), Output/Show checked; kerf 0.00 mm, tabs 0, tab size 0.50 mm, skip inner shapes, lead-in 0 mm, overcut 0 mm, laser on/off delay 0 ms; Reset to defaults and OK. | Manual chapter 7 |
| `docs/manual/assets/test-patterns-dialog.png` | 1124×768 | **Material Test** window with **Cut Test** and **Engrave Test** tabs (Engrave Test active) and the Test dropdown on Default with Save as…/Rename…/Delete/Export…/Export all…/Import… beside it: Skull, 10 mm, 2 mm gap, X/Y 10 mm, Fill (contour), horizontal Speed 100→500 mm/s (5 columns), vertical Power 10→100 % (5 rows), fixed Passes 1 and Interval 0.100 mm, Labels & axes and Heading “Material test” checked, text & marks intensity 15 % at 200 mm/s, Add border Mark (a border around the whole test), Preview showing the 5×5 engraved skull grid with heading, axis names, labels and the border; Frame/Start/Close. | Manual chapter 7; README new-in-release; website new section |
| `docs/manual/assets/preview.png` | 762×587 | **Preview: design** with the demo sign: “Burn 2454 mm · travel 1636 mm · about 0m 30s”, Lines mode, Show travel checked, Finished at 0:30/0:30, the sign drawn on the white 381 × 305 mm bed with red cut outline and four mounting holes, black logo/text, cyan lines and magenta spark. | Manual chapter 8 |
| `docs/manual/assets/rotary-preview.png` | 787×587 | **Preview: design** with Rotary enabled: header reports Ø 70.0 mm, circumference 219.9 mm, workpiece height 210.0 mm, horizontal left-to-right. The demo sign is wrapped around a horizontally turning light-grey cylinder (turned slightly by dragging); Lines mode, Show travel, Finished 0:30/0:30. | Manual chapter 8; README new-in-release; website (site assets) |
| `docs/manual/assets/rotary-workspace.png` | 1500×950 | EtchRay 0.3.7 workspace with **Rotary** enabled: the canvas is shrunk to the unwrapped workpiece (210 × 219.9 mm) with dotted centre/quarter alignment guides; the quick Rotary work area panel shows workpiece diameter 70.00 mm, circumference 219.91 mm, workpiece height 210.00 mm, Horizontal, Left to right and work area 210.00 mm × 219.91 mm. The Laser panel is scrolled down so the complete Rotary work area is visible. Demo sign sits inside the rotary area; layer list and Layers panel visible. | Manual chapter 9; README new-in-release; website hero/new section |
| `docs/manual/assets/about-dialog.png` | 395×326 | **About** window: EtchRay, Version 0.3.7, built from the EtchRay repository, branch `release/V0_3_7`, commit `2fcb1c95`, original project link (BurnCraft), GPL-3.0-or-later notice, fork link and the DeepSeek development-assistance credit. | Manual chapter 14; website new section |
| `docs/manual/assets/icon.png` | 256×256 | EtchRay brand icon (256 px PNG from `assets/brand/etchray.svg` / icon set); used as manual cover/logo and copied into `site/assets/icon.png`. | Manual cover, website assets |
| `docs/manual/assets/demo-sign.svg` | SVG | Editable demonstration sign used for the captures (A5 landscape 210 × 148 mm; red cut outline + mounting holes, black wordmark and bracket motif, cyan kerf lines, magenta beam spark). | Captures and markup reference |

### Copies used by the README and website

- `assets/screenshots/main-window.png` — identical to the clean main workspace capture (see above).
- `assets/screenshots/settings-origin-fonts.png`, `rotary-workspace.png`, `rotary-preview.png`,
  `find-my-laser-network.png` — copies of the matching manual assets, used by the README.
- `site/assets/` — generated copy of every file in `docs/manual/assets/` made by
  `python3 scripts/build-site-manual.py`; do not edit `site/assets/` by hand.
- `site/EtchRay-User-Manual.pdf` — generated copy of `docs/manual/EtchRay-User-Manual.pdf`.
- `site/manual.html` — generated navigable manual from `docs/manual/manual.html`.
- `site/icon.png` — 512 px public site/app icon (`assets/icons/icon-512.png` copy); `site/manual.css`
  and `site/style.css` are website stylesheets (different from the print `docs/manual/manual.css`).

### Non-screenshot brand assets

- `assets/brand/etchray.svg` is the vector source for the app icon; `crates/etchray/build.rs`
  rasterises the `.ico`, window icon and Linux theme PNGs at build time.
- `assets/icons/icon-{16,20,24,32,40,48,64,128,256,512,1024}.png` are pre-rendered theme sizes;
  `assets/icon.png` and `assets/icon-sizes.png` are derived branding images.
- `assets/windows/installer-welcome.bmp` and `installer-small.bmp` are the Inno Setup wizard
  sidebar and header images derived from the EtchRay brand icon and colours.
- `scripts/make-placeholders.sh` is the legacy placeholder generator; never use it for release
  screenshots.

## Refresh checklist

When a release or visible UI change affects an image:

1. Capture from a build made after the version bump so the top-right version label matches
   `Cargo.toml`. Use the setup above and `docs/manual/assets/demo-sign.svg`. The version-bearing
   set is listed in `docs/manual/assets/screenshot-versions.json`: `main-window.png` (and its
   README copy), `workspace-annotated.png`, `rotary-workspace.png` (manual and README copies) and
   `about-dialog.png`.
2. Update the matching file(s) in `docs/manual/assets/` and the README copy in
   `assets/screenshots/` if the README uses it. Keep `workspace-annotated.png` badges accurate to the
   current layout. Then set `captured_for` in `docs/manual/assets/screenshot-versions.json` to the
   new version — only after every listed image has been recaptured.
3. Rebuild the print PDF and website manual:
   ```sh
   WEASYPRINT=/path/to/venv/bin/weasyprint sh scripts/build-manual.sh
   python3 scripts/build-site-manual.py
   ```
4. Run `python3 scripts/check-docs.py` (checks image references, copies, version stamps and PDF
   freshness) and inspect any image you changed.
5. Update this guide with the new date, release and any changed image content. Do not claim images
   or the PDF are current unless the generator was actually rerun and the output checked.

## Capturing recipe used

The environment recipe in `AGENTS.md` works for the app window (1500 × 950 at `0,0` on a
1600 × 1000 Xvfb screen). A temporary `XDG_DATA_HOME` with a saved GRBL machine profile avoids
touching the real user configuration; pass `docs/manual/assets/demo-sign.svg` as the startup file,
click an empty canvas point to deselect, press `Ctrl+2` to zoom to the sign, then open the dialog
or panel to capture. Crop dialogs to their window border (about 1 px margin) and leave full-window
captures at 1500 × 950. Run `scripts/check-docs.py` afterwards.
