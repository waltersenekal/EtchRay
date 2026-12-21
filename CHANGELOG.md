# Changelog

All notable changes to EtchRay are recorded here.

This is the official EtchRay project. It began as a fork of BurnCraft; the original project and
source are at [DnG-Crafts/BurnCraft](https://github.com/DnG-Crafts/BurnCraft).

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and the project uses
[semantic versioning](https://semver.org/).

## [0.3.1] — 2026-12-21

### Changed

- Automated release build. See the GitHub release notes for the changes in this version.

## [Unreleased]

### Added

- **Rotary work area and cylinder preview:** ticking **Rotary** opens quick settings for workpiece
  diameter or circumference (auto-updating), workpiece height, direction (Horizontal/Vertical) and
  two orientations per direction. The canvas always shrinks to the rotary work area with dotted
  centre and 25/75% alignment guides. Preview shows the job on a turning cylinder (left-drag turns
  it, right-drag pans) and jobs, framing and G-code export are clipped to the rotary work area.
- **Positions count from the machine origin:** Settings offers Machine origin, Bottom left or Top
  left. Status bar, rulers, grid snapping, edit bar, Move tab and origin marker follow the chosen
  corner. Existing `y_up` preferences migrate automatically.
- **Embed fonts in saved projects:** optional Settings checkbox stores the font files used by text
  shapes inside the `.etchray` file. Opening a project loads them into EtchRay's memory only;
  nothing is installed system-wide. Standard TrueType/OpenType fonts work on Windows, Linux and
  macOS.
- **Nested groups:** grouping an existing group inside another keeps the earlier grouping, so
  ungrouping the outer combination restores the inner groups. Group and Ungroup toolbar icons stay
  visible and light up when applicable; they use refreshed artwork.
- **Share to Device:** save a project and show a QR code to download it to a phone or tablet on the
  same network for 15 minutes.
- **Linux packages:** `.deb` and AppImage builds alongside the portable Linux archive, with desktop
  entry, icons and documentation.
- **Updated documentation and website:** new screenshots for rotary, preview and settings; README
  notes for rotary, origin and embedded fonts; a navigable online user manual at etchray.com.

### Changed

- **Faster complex vector and SVG fills:** parallel region conversion with rayon, a single
  even-odd overlay for multi-subpath shapes, unary unions, a quicker nesting test, active-edge
  scan lines and batched canvas fill drawing. Dense designs now preview and edit smoothly.
- README and user manual are updated for the new rotary, origin, font-embedding and packaging
  features.

### Fixed

- Grouping a group inside another no longer discards the inner group when the outer group is
  ungrouped.

## [0.3.0] — 2026-12-05

### Added

- **Material library:** saved settings are now organised per material, for example `MDF 3 mm`,
  `MDF 16 mm`, `Glass` and `Aluminium`, with separate **Line**, **Fill (scan line)**,
  **Fill (contour)** and **Image** recipes. A **Default** material supplies the fallback for every
  mode, and a material can opt out of any of them. Materials can be added, edited, copied,
  deleted, imported and exported.
- A material drop-down in the **Cuts / Layers** heading. Choosing a material applies its recipes
  to every cutting layer, each according to its mode; new layers and **Move to Layer → New layer**
  start from the active material.
- **Colour schemes:** Original, EtchRay Dark, EtchRay Light and a Custom scheme, with matching
  board themes.
- **File → Settings** (`Ctrl+,`) for app and machine settings, with export and import.
- New EtchRay icon set, including Linux desktop/theme icons and an `--install-desktop` helper.
- Preview **Fill window** now remembers the floating window's position and size.

### Changed

- The project is fully rebranded as EtchRay, including the `etchray` app crate, the `er-*` library
  crates, executable and package names, the site and the manual.
- Old flat cut presets are migrated into the new material library on first launch; the selected
  material is remembered between runs.
- The release process now follows the release-branch workflow, with `AGENTS.md`,
  `CONTRIBUTING.md`, a pull-request template and updated release documentation.
- Release packaging and the manual now present EtchRay as the official project; the BurnCraft
  lineage and GPL notices remain.

### Fixed

- Preview no longer loses its window position and size when switching **Fill window** on and off;
  unticking it puts the window back where it was.
- Linux desktops now show the EtchRay icon (Wayland theme icon and `.desktop` entry).

## [0.2.4] — 2026-12-05

### Changed

- Automated release build. See the GitHub release notes for the changes in this version.

## [0.2.3] — 2026-11-30

### Changed

- Automated release build. See the GitHub release notes for the changes in this version.

## [0.2.2] — 2026-11-29

### Changed

- Automated release build. See the GitHub release notes for the changes in this version.

## [0.2.1] — 2026-11-29

### Added

- Machine profiles with laser spot size, interval/overlap fill spacing, a material library, and
  GRBL maximum-speed limits read from `$110` and `$111`.
- Preview zoom and pan, fill-window mode, remembered travel setting, opening at 100% stopped, and
  a hidden head marker at the start and end of a job.
- A `Close Shape` repair for outlines that arrived as separate lines, also available from the
  right-click menu.
- Test-pattern improvements: an optional heading and border, fill-only speed/power cells, and
  speeds capped to the machine.
- **External Tools → boxes.py**, with attribution and no bundled boxes.py code.
- An **About EtchRay** window showing the source branch, commit and a link to the original
  project.
- A PDF user manual, this changelog and a repeatable manual build script.

### Changed

- Canvas fills now draw the real toolpaths at the machine spot width instead of a raster
  approximation, including edge contours.
- Nested outlines are treated as holes and duplicate outlines count once; offset fill steps
  inward from the previous ring instead of re-offsetting the original.
- SVG text uses installed fonts for generic families such as `sans-serif`, instead of silently
  dropping text when Arial is missing.
- Imported designs are framed on the canvas, and curve flattening matches the Preview more
  closely.
- The Windows zip, macOS app bundle and source tree now include the user manual; the changelog is
  part of the source distribution.

### Fixed

- Missing top and bottom edges on the alternating mirrored walls of a boxes.py SVG. Collinear
  points produced NaN miter joins in the canvas tessellator.
- Offset-fill freezes on dense or nested artwork.
- SVG labels disappearing when the generic font family pointed at a missing font.
- Preview panning, zoom, travel setting and fit-to-job not being remembered or applied.
- Imported files remaining partly outside the visible canvas.

## [0.1.0] — 2026-10-30

### Added

- First packaged Windows build of the EtchRay fork.
- Design workspace with drawing, node editing, text, path tools, booleans, offset, arrays,
  nesting and parametric constraints.
- Layer modes for line, fill, fill + line and image work, with per-layer speed, power, passes,
  interval, kerf, tabs, lead-ins and overruns.
- Import and export for EtchRay projects, SVG, DXF, PDF/Illustrator, LightBurn, RDWorks,
  LaserPecker, images, EPS/PostScript, HPGL, G-code and Ruida job files.
- Machine support for Ruida, GRBL, Marlin, Smoothieware, custom G-code, BJJCZ/LMC galvo and
  LaserPecker LP2 controllers.
- Toolpath Preview with a time estimate, playback, realistic materials and a camera overlay.
- Production helpers including the box generator, barcode/QR, variable text, image tracing,
  PixScan, stencils, inlay, contour cut, rhinestones, lattice and shadow boxes.
- Run controls, production queue, rotary setup, remote monitoring and GRBL machine settings.

---

The original BurnCraft project is maintained at
[DnG-Crafts/BurnCraft](https://github.com/DnG-Crafts/BurnCraft). EtchRay is an independent project
and offers no warranty; see `LICENSE` and `NOTICE`.
