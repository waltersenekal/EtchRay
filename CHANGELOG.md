# Changelog

All notable changes to EtchRay are recorded here.

This is the official EtchRay project. It began as a fork of BurnCraft; the original project and
source are at [DnG-Crafts/BurnCraft](https://github.com/DnG-Crafts/BurnCraft).

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and the project uses
[semantic versioning](https://semver.org/).

## [0.3.7] — 2026-12-28

### Added

- **LightBurn-style Material Test:** **Tools → Material Test** now has **Cut Test** and
  **Engrave Test** tabs with independent horizontal and vertical sweeps over **Speed**, **Power**,
  **Passes** and **Interval**, editable fixed values, and a live preview. Cells can be Square,
  Heart, Skull, Alien, Diamond or Circle; Engrave Test supports Fill (scan line), Fill (contour)
  and Image engraving. Heading, labels and axis names have their own marking intensity and speed,
  and **Add border** can leave off, mark or cut out a border around the whole test. Each tab keeps
  saved **Default** and named presets with Save as, Rename, Delete, Export, Export all and Import;
  the last used test is reopened next time and saved tests are included in settings export/import.
  The older speed × power, line-interval, focus and kerf patterns remain under
  **Tools → Material Test Old**.
- **Flatpak release bundle:** releases now include
  `EtchRay-<version>-linux-x86_64.flatpak`, built from the Freedesktop 26.08 runtime with network,
  Wayland/X11, DRI and device access for USB serial lasers, cameras and Ethernet controllers, plus
  read-only user fonts. Flatpak builds are detected and update through Flatpak rather than
  replacing their own files. The app ID is now `com.etchray.EtchRay`.
- **EtchRay Farm Docker image:** every release publishes
  `ghcr.io/waltersenekal/etchray-farm:<version>` and `:latest`; `docker/compose.published.yaml`
  runs the pulled image with host networking and Caddy, and the farm docs cover the published image
  and bundle workflows.

### Changed

- **Text settings and Laser panel:** text options (font, height, spacing, alignment, bold, italic,
  upper case, welded) moved from the top bar into the **Shape** tab for selected text or while the
  Text tool is active. The **Laser** panel is ordered by task — connection, job placement, run
  controls, framing and preview — and labels are clarified (`Position X/Y`, `Burn selected shapes
  only`, `Layers`).
- Tooltips are offset from the mouse pointer so they no longer cover the cursor or the control
  being hovered.
- README, manual, PDF, website and release docs updated for 0.3.7, including the Flatpak bundle
  and published farm image; version-bearing screenshots recaptured for 0.3.7.

### Fixed

- Windows no longer shows missing-glyph boxes for UI symbols; monochrome symbol fonts are bundled,
  and the jog panel's Home button uses the house symbol consistently.
- Discarding changes while closing no longer recreates the recovery backup.

## [0.3.6] — 2026-12-27

### Added

- **Model Context Protocol (MCP) servers (#17):** the desktop app has an optional local MCP server
  at `http://127.0.0.1:8789/mcp` with a settings tab, token authentication, tool discovery,
  per-tool toggles, an activity log and 32 document/machine tools. Design tools create, edit,
  check and preview the workspace; machine tools require the explicit **Work directly with your
  machines** risk agreement, and starting or resuming a laser job asks for approval in EtchRay.
  The farm daemon has `POST /mcp` with the same token auth, `[mcp]` configuration, console
  Settings toggles and audit trail (`mcp.<tool>`); machine/job tools stay hidden until an admin
  enables the risk agreement and still obey each machine's start authority and service lock.
- **Layer reordering:** drag a layer by its handle or use the right-click **Move layer up/down**
  menu. The layer list order is the processing order (top cuts first) for jobs, Cut Order,
  palettes, the Move to Layer menu and MCP `list_layers`. Custom order is saved in `.etchray`.
- **Open-stroke outline handling:** open lines and curves on Line layers are no longer flagged as
  broken outlines. Instead, EtchRay warns about outlines that look closed but have a small gap
  (relative to path length, or separate lines whose ends stop within 2 mm). Warnings can be
  **ignored**, saved with the project and undone; before starting a job with pending warnings,
  the confirmation lists them and asks whether to continue.
- **Tabbed Settings:** the Settings window is split into General, Appearance, Backup, Remote,
  Farm and MCP tabs, anchored at a fixed top-left so switching tabs only grows/shrinks down and
  right.
- **Extend tool** in the left toolbar, and **Break Apart** / **Offset** in the canvas context
  menu. **Double-click a compound path** to select one component.
- **Self-install updates and Windows installer (#13):** update checks can install AppImage,
  `.deb`, portable and Windows zip/installer builds the same way EtchRay was installed, and the
  release now publishes the Inno Setup `EtchRay-<version>-windows-x86_64-setup.exe`.

### Changed

- Settings and MCP farm console settings are editable in the console; farm plans, queues, jobs
  and tools remain protected by API tokens, roles, service locks and the audit trail.
- Preview clips the job to the work area and simulates from the machine's start position.
- Canvas allows zooming in much further.
- Trim shows a hover preview of only the piece that will be removed.
- Dependencies and the Rust toolchain were updated to current releases.
- Release checks guard version-bearing screenshots against stale versions.

### Fixed

- Framing paths are aligned and speed limits are enforced on motion commands.
- Trim recognizes near-touching and tangent outline contacts.
- Selecting a thin line from the resize handles no longer resizes it unexpectedly.
- SVG/DXF imports drop tiny corner spikes before drawing.
- Overlapping open lines that form a closed outline can be repaired with **Join and close**.

## [0.3.5] — 2026-12-24

### Changed

- **Prebuilt macOS downloads temporarily paused:** GitHub-hosted macOS runners have been
  capacity-constrained and release jobs kept timing out waiting for a runner. Releases now attach
  Windows and Linux builds only; macOS users build locally with the Xcode command-line tools and
  `sh scripts/macos-app.sh`. Prebuilt macOS app and DMG downloads will be added back when GitHub
  has more macOS capacity.
- GitHub Actions were updated to Node 24 versions (`actions/checkout@v7`, `setup-python@v7`,
  `setup-node@v7`, `upload-artifact@v7`, `download-artifact@v8`, Pages actions, and
  `softprops/action-gh-release@v3`) to remove the Node.js 20 deprecation warnings.
- README, release documentation, manual and website document the local macOS build path and the
  current `release/V0_3_5` branch.

## [0.3.4] — 2026-12-24

### Added

- **Moshiboard MS10105 support:** older CO₂ lasers with a Moshiboard MS10105 V4.XX controller are
  supported through the CH341 USB board (`crates/er-moshi`). Desktop and farm support connecting,
  homing, jogging, laser-off framing and streamed jobs, with flip/swap orientation settings and
  speeds up to 256 mm/s. Moshi programs are built with the protocol ported from MeerK40t (MIT,
  credited in `NOTICE`); layer power is ignored because power is set on the machine's knob.
  Pause/resume is not supported yet, and the driver needs hardware validation.
- **NewlyDraw / Newly support:** controllers with USB ID `0471:0999` are supported through
  `crates/er-newly`, porting MeerK40t's USB transfer (interrupt length/confirmation plus bulk
  payload) and HPGL command builder (MIT, credited in `NOTICE`). Settings cover layer power under
  a configurable maximum, optional PWM and PWM frequency, cut/move currents, travel speed and
  flip/swap orientation. Desktop and farm support home, jog, laser-off framing, streamed jobs and
  pause/resume/stop commands. Raster scanline output and live position/job-status reporting remain
  unimplemented; hardware validation is needed.
- **K40 M3 Nano board selection and hardware PWM:** the existing K40/Lihuiyu driver can be set to
  the M3 Nano board (M3 speed codes) and optionally to send the M3 hardware-PWM `AT1 m n` command
  before each layer, scaling layer power under a configurable maximum (default 30 %). This is
  intended for M3 Nano firmware 2024.01.18g or newer; older M3 boards behave like an M2+ and
  should leave PWM off. Desktop, farm and `.erdev` import expose the new options. Hardware
  validation is needed, and setting the maximum too high can damage a tube.

### Changed

- **macOS release build:** Apple Silicon and Intel builds, universal app assembly, signing,
  packaging and DMG creation now run in one `macos-15` job instead of three separate macOS runner
  jobs. The job cross-compiles `x86_64-apple-darwin` on the Apple Silicon runner and keeps the
  same universal zip and DMG artifact names. This reduces exposure to GitHub's hosted macOS
  runner capacity queues; the first run of the cross-compiled job needs to be checked in Actions.
- README, release documentation and the user manual cover the new controllers and M3 PWM.

## [0.3.3] — 2026-12-24

### Added

- **BSL / SeaCAD DBK2JP galvo support:** cheaper BSL galvo boards are now supported through the
  vendored CtrlBSL driver (`crates/er-bsl`, WTFPL, credited to gamerpaddy). The Devices dialog and
  wizard offer Auto, BJJCZ / EZCad2 or BSL / DBK2JP board selection, with jobs, red-light framing,
  point moves and abort handling. CO2 and fiber output are verified by the CtrlBSL author; UV,
  green, YAG and MOPA remain unverified, and pause/resume is not supported on BSL boards yet.
- **K40 / Lihuiyu M2 Nano support:** stock K40 controllers using the CH341 USB board and
  LHYMICRO-GL protocol are supported through the vendored Tlaku Lihuiyu driver (`crates/er-k40`,
  MIT, credited to Tlaku and MeerK40t). Desktop and farm support homing, jogging, laser-off
  framing, streamed jobs, progress and pause/resume/stop (farm). Power is set on the machine's
  knob; the M2 Nano has no software power control, and maximum speed is 140 mm/s. This driver
  needs hardware validation.
- **Prebuilt macOS releases:** GitHub Actions builds Apple Silicon and Intel binaries on native
  macOS runners, merges them into a universal app bundle, ad-hoc signs and verifies it, checks the
  minimum macOS version, smoke-tests `--version`, and publishes both
  `EtchRay-<version>-macos-universal.zip` and `EtchRay-<version>-macos-universal.dmg` with each
  release.
- **`--version` / `-V` command-line flag** for build diagnostics and release smoke tests.

### Changed

- Galvo connections auto-detect a BJJCZ/EZCad2 or BSL/DBK2JP board, and the desktop, farm and
  wizards expose the new board and controller choices. BSL and K40 streamed jobs react promptly
  to Stop (and K40 to Pause/Resume) in both the desktop app and farm.
- README, user manual, farm guides, release documentation and screenshots updated for the new
  controllers and macOS releases; branch policy documentation now describes branching from the
  current release branch (`release/V0_3_3`).

### Fixed

- **Galvo EZCad2 connection timeout (#12):** the identity correction table's 4,225
  `WRITE_COR_LINE` commands are write-only; the driver had waited for replies and failed connect
  with `USB error: Operation timed out`. They are now sent without reading replies.

## [0.3.2] — 2026-12-23

### Added

- **Find My Laser on USB or the network:** the finder first asks USB or Network. Network scans
  the whole local subnet using the real netmask (or an IP range), with the controller type list
  starting with Other, then GRBL / G-code, then Ruida. Ruida uses fixed UDP port 50200; GRBL and
  Other accept port lists or an all-ports scan with a longer-search warning. Only controllers that
  answer as that type are reported. A network G-code controller is added with its host and TCP port
  and connects over TCP; an unidentified Other service is shown but cannot be added automatically.
- **Update checks and Help menu:** Settings → Updates → Check for updates on startup (on by
  default, remembered when unchecked); Help → Check for updates reports newer, up to date, local
  build ahead, or failure in a popup with a release link; Help guide opens EtchRay's online manual;
  About is renamed and moved to the end of the Help menu. PRIVACY.md notes the GitHub release check.
- **Live progress and finish time:** jobs on controllers that report progress show elapsed time,
  estimated total time and ETC as the local clock completion time, recalculated from actual
  progress. Ruida and galvo show elapsed running time only; Ruida completion is detected when the
  controller stops moving after starting (with estimate fallback). The remote monitoring page
  recalculates remaining time from progress too.
- **Live nozzle position on the design:** the nozzle marker shows the actual machine position
  during a job and follows the selected rotary axis (Y, Z or the fourth/A axis). GRBL and Marlin
  status parsing now carries Z and A positions through to the live marker and Move tab.
- **Rotary settings saved in projects:** rotary enabled state, circumference, workpiece height,
  direction and orientation are stored in the project and applied when it opens; jobs and framing
  stay clipped to the rotary work area.
- **EtchRay Farm release bundle:** Linux releases now build and publish
  `EtchRayFarm-<version>-linux-x86_64.tar.gz`, containing `etchrayd`, the built browser console,
  Dockerfile, Compose files (with Caddy for HTTP/HTTPS), setup guide, farm design notes, README,
  CHANGELOG, LICENSE, NOTICE and BUILD-INFO. The release job attaches it with the other assets.
- **Screenshot and documentation index:** every manual/website image has an entry in
  `docs/IMAGE-GUIDE.md` describing what it shows and where it is used, plus a doc consistency
  check script.

### Changed

- Farm jobs are mapped from design coordinates into machine coordinates using each machine's
  configured origin corner (all four corners), and legacy 0.3.1 plans and queued jobs are migrated
  once by their saved machine settings so they are not cut in the wrong place. New farm machines
  default to the usual origin for their controller (GRBL bottom-left, Ruida top-right, galvo and
  LaserPecker top-left); imported and existing origins are preserved. The farm console closes its
  import summary with Done.
- The serial port picker stays open while typing a path or refreshing the list.
- Release documentation, contributing/releasing guides, PR template and farm guides now refer to
  `release/V0_3_2`; the README, user manual, PDF manual and website were refreshed for 0.3.2 with
  new screenshots. All images were recaptured from EtchRay 0.3.2.

### Fixed

- Closed fill regions whose outline subpaths use mixed winding directions now fill correctly instead
  of cancelling areas out.
- Rotary jobs and framing are clipped to the rotary work area so nothing outside it can burn.
- Live rotary head coordinates follow the configured Y, Z or A axis instead of always using Y.
- Legacy farm plan/queue geometry and machines with non-top-left origins no longer cut mirrored or
  offset from the home corner.

## [0.3.1] — 2026-12-21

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
