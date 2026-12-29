<p align="center">
  <img src="assets/icon.png" alt="EtchRay icon" width="128" height="128">
</p>

<h1 align="center">EtchRay</h1>

<p align="center">
  <b>Design, prepare and run jobs on laser cutters and engravers.<br>Free and open source, fast, and written in Rust.</b>
</p>

<p align="center">
  <img alt="Language: Rust" src="https://img.shields.io/badge/language-Rust-b7410e">
  <img alt="License: GPL-3.0-or-later" src="https://img.shields.io/badge/license-GPL--3.0--or--later-blue">
  <img alt="Platforms: Windows, macOS, Linux" src="https://img.shields.io/badge/platform-Windows%20%7C%20macOS%20%7C%20Linux-0078d4">
  <img alt="Status: early development" src="https://img.shields.io/badge/status-early%20development-orange">
</p>

<p align="center">
  <a href="https://etchray.com">Website</a> ·
  <a href="https://etchray.com/manual.html">Online manual</a> ·
  <a href="https://github.com/waltersenekal/EtchRay">Source code</a> ·
  <a href="CONTRIBUTING.md">Contributing</a>
</p>

![EtchRay: a design on four colour layers, the layer list, and the Laser panel](assets/screenshots/main-window.png)

EtchRay is a desktop app for laser cutters and engravers. It covers the whole workflow in one window: draw or import a design, assign cut, fill and image settings by layer, preview the toolpath with a time estimate, then frame and run the job on the machine. It is free software under the GPL, with no accounts, paid tiers, telemetry or advertising, and anyone is welcome to use it and contribute to it.

It drives **Ruida** DSP controllers (most CO2 lasers), **G-code** machines (GRBL, xTool, Marlin, Smoothieware, plus diode lasers like the LaserPecker LP2 Plus) and **galvo** fiber/UV/CO2 markers. It also opens **LightBurn** project files and device profiles, **RDWorks** projects and **LaserPecker Design Space** projects, so you can bring your existing work with you.

> [!WARNING]
> EtchRay is in early development. Ruida over Ethernet has been run on real hardware (RDC6445G). The other drivers are tested against simulated controllers only. Lasers are dangerous: always supervise a running job, keep the lid closed, and keep a fire extinguisher nearby. See [Safety](#safety).

> [!TIP]
> **New to EtchRay?** Read the [online user manual](https://etchray.com/manual.html) or the [PDF manual](docs/manual/EtchRay-User-Manual.pdf) for a step-by-step walkthrough, from adding your laser to running your first job.

> [!NOTE]
> **Lineage:** EtchRay began as a fork of [BurnCraft](https://github.com/DnG-Crafts/BurnCraft) by DnG-Crafts and continues as an independent project. The original code and copyright remain with its authors under the GPL-3.0; see [NOTICE](NOTICE).

> [!NOTE]
> **Checkout what is new** In the [discussion->anounchments](https://github.com/waltersenekal/EtchRay/discussions/categories/announcements) i have included for each release video clips and or screenshots to showcase the changes

---

## Contents

- [Highlights](#highlights)
- [Supported lasers](#supported-lasers)
- [Features](#features)
- [Help](#help)
- [Origin and coordinates](#origin-and-coordinates)
- [Getting started](#getting-started)
- [Connecting your laser](#connecting-your-laser)
- [Keyboard shortcuts](#keyboard-shortcuts)
- [Project structure](#project-structure)
- [Development](#development)
- [Roadmap](#roadmap)
- [Safety](#safety)
- [Acknowledgements](#acknowledgements)
- [License](#license)

---

## New in this release

### LightBurn-style Material Test

EtchRay 0.3.7 rebuilds **Tools → Material Test** as a LightBurn-style test grid with **Cut Test**
and **Engrave Test** tabs. Pick **Speed**, **Power**, **Passes** or **Interval** independently for
the horizontal and vertical sweeps, choose the number of steps, and set the fixed values for the
remaining parameters. Cells can be Square, Heart, Skull, Alien, Diamond or Circle; Cut Test cuts
each cell out with the Line recipe, and Engrave Test uses Fill (scan line), Fill (contour) or
Image engraving. Heading, labels and axis names have their own marking intensity and speed, and
**Add border** can leave off, mark or cut out a border around the whole test. The Preview updates
with every change.

Each tab keeps saved **Default** and named presets: Save as…, Rename…, Delete, Export…,
Export all… and Import…; the last used test reopens next time, and saved tests are included in
Settings → Backup → Export settings. The older speed × power, line-interval, focus and kerf
patterns remain under **Tools → Material Test Old**. See [Material Test](docs/manual/manual.html#material-test).

<p align="center">
  <img src="docs/manual/assets/test-patterns-dialog.png" alt="The Material Test window on Engrave Test showing the saved test dropdown, a skull contour grid with preview, labels, axis names and a marked border" width="70%">
</p>

### Text settings in the Shape tab and a clearer Laser panel

Text options — font, height, letter and line spacing, alignment, bold, italic, upper case and
welded — moved out of the top bar into the **Shape** tab whenever text is selected or the Text
tool is active. The **Laser** panel is now ordered by task: connection, job placement, run
controls, framing and preview. Labels are clearer too: **Position X/Y**, **Burn selected shapes
only** and the **Layers** panel. Tooltips are also offset from the mouse pointer so they no longer
cover the cursor or the control you are hovering.

### Flatpak bundle, Farm Docker image and Windows icon fix

Linux releases now include a single-file Flatpak bundle,
`EtchRay-<version>-linux-x86_64.flatpak`, built from the Freedesktop 26.08 runtime with access
for USB serial lasers, cameras, network controllers and user fonts. Flatpak builds update through
Flatpak itself rather than replacing their own files, and the app ID is now
`com.etchray.EtchRay`. The EtchRay Farm server is also published as a Docker image at
`ghcr.io/waltersenekal/etchray-farm` (see [GitHub Packages](https://github.com/waltersenekal?tab=packages&repo_name=EtchRay));
`docker/compose.published.yaml` runs the pulled image with host networking and Caddy. On Windows,
monochrome symbol fonts are bundled so UI icons no longer depend on system font fallback, and
discarding changes while closing no longer recreates the recovery backup.

---

## Highlights

- **A full design environment:** shapes, paths, node editing, text in any installed font, booleans, offsets, arrays, nesting, alignment, barcodes and QR codes, image tracing.
- **Layer-based cut settings:** Line, Fill, Fill + Line and Image modes with speed, power, passes, intervals, dithering, kerf, tabs, lead-ins, overscan and cross-hatching.
- **Several controller families:** Ruida (Ethernet/USB), GRBL / xTool / Marlin / Smoothieware / custom G-code (USB serial or network TCP), BJJCZ galvo boards (USB) and the LaserPecker 2 (USB). Ruida plain horizontal fills are sent as native scan layers, GRBL jobs are checked against the controller's reported work offset (WCO) as well as the bed, scanning offset can follow a speed table (imported from LightBurn `.lbdev` `ReverseIntervals`), and FluidNC jobs can be uploaded to SD/flash through its web interface and run by the controller (`$SD/Run` / `$LocalFS/Run`, progress from `SD:`).
- **Machine profiles and discovery:** keep a list of lasers, switch between them, find controllers over USB or the network with **Find My Laser**, import LightBurn `.lbdev` device files and `.lbzip` exports (for example the ones LaserPecker publishes), and export your machines to EtchRay `.erdev` files to move them to another computer.
- **EtchRay Farm release bundle:** an always-on server with a browser console that owns several lasers (GRBL including network and USB serial, Ruida over Ethernet or USB, galvo and LaserPecker 2), one queue per machine and a human Start gate, plus **Send to Farm** in the desktop to plan and queue a design. Queues, history and plans survive a restart, and the Linux release includes the farm server, web console and Docker/Caddy bundle. See [the getting-started guide](docs/farm-getting-started.md).
- **Opens LightBurn files:** `.lbrn2` / `.lbrn` projects open with their layers, shapes, groups, images and editable text.
- **Opens RDWorks files:** `.rld` projects saved by RDWorks V8 open with their layers (colour, mode, speed, power, output), lines and curves, text, pictures and groups.
- **Opens LaserPecker Design Space files:** `.lp2` projects open with their shapes, text, pictures and groups on Fill, Picture, Line and Cut layers, with each layer's depth, power, passes and resolution.
- **Accurate preview:** see every burn, overscan and travel move with a scrubber and a time estimate before you fire the laser, or play the job as a simulation. With rotary enabled, Preview shows the job on a turning cylinder instead of a flat bed; a **3D view** tilts the bed and job as an orbitable slab in Lines or Realistic mode.
- **Check Design:** finds near-closed outlines, duplicates, shared edges, tiny leftovers, shapes off the bed and holes that would close up under the layer kerf before a job, with one-click fixes and **Ignore** for intentional warnings. Geometry operations and effects validate their paths (finite coordinates, well-formed closed subpaths) before results are cached or handed back to the document, falling back to the unchanged source rather than accepting malformed geometry. Open lines and curves on Line layers are valid strokes; a box or loop with a small gap, or lines that meet end to end without being joined, are reported with the exact spot to zoom to and a safe **Join**, **Close** or **Ignore** action. Double-click a problem (in the check window, or the warning in the status bar) to jump to it and again to step through the rest. Starting a job with pending warnings asks whether to continue.
- **Variable text:** serial numbers, dates and CSV merge for batches of tags, labels and name plates.
- **Camera overlay:** line up designs on the material using a local webcam or a network camera (HTTP MJPEG/JPEG snapshot natively, RTSP/RTMP with ffmpeg), with residual offset/scale/rotation fine tuning and portable JSON camera profiles.
- **Print and Cut:** add three registration marks around the design or selection, print/export at 100%, measure the printed mark centres with the laser head, and align the design by rigid, uniform-scale or affine fit (with residual and print-scale warnings). Marks are never sent to the laser.
- **Box generator:** finger-jointed boxes and living hinges, sized by inside or outside dimensions, with kerf compensation and joint-fit warnings against the narrowest finger.
- **External tools:** **External Tools → boxes.py** opens the public [boxes.py](https://boxes.hackerspace-bamberg.de/) box generator in your browser. EtchRay is not affiliated with boxes.py — we just love what they made and take no credit for their work.
- **Rotary support:** engrave around tumblers, glasses and other cylinders with a roller or chuck. Set diameter/circumference, workpiece height, direction and orientation; see the work area on the canvas with centre/quarter guides and preview it on a turning cylinder; jobs are clipped to the rotary area.
- **MCP server:** optional local Model Context Protocol server for AI assistants with document editing, preview images, machine tools gated by a risk agreement, per-tool toggles and approval before a laser job starts; the farm daemon serves MCP too. See the manual for setup.
- **Remote monitoring:** watch progress, elapsed time, recalculated time left and the camera from your phone, and pause or stop the job.
- **Prevent sleep while running** (Settings → General, off by default): keeps the system awake only while a job or machine motion is active, so long USB serial jobs are not dropped by automatic sleep or hibernation.
- **Share to Device:** save the project and scan a QR code to download it to a phone or tablet on the same network.
- **Portable text:** text stores its outline, and fonts used by text can optionally be embedded in the project for editing on other computers.
- **Fast and self-contained:** a single native executable with no runtime to install.

## Supported lasers

| Controller | Connection | Typical machines | Status |
|---|---|---|---|
| **Ruida** RDC644x / 654x (incl. RDC6445G), RDC634XG, RDL9635 | Ethernet (UDP) or USB | Most CO2 laser cutters | ✅ Ethernet tested on hardware · USB untested |
| **GRBL** 1.1 (M4 dynamic or M3 constant power) | USB serial | Diode lasers, hobby CNC lasers, LaserPecker LP2 Plus | ✅ Tested on hardware |
| **xTool D1 family** | USB serial | xTool diode lasers (no `$J=`, idle-only status poll, `M2` motion) | ⚠️ Untested on hardware |
| **Marlin** (laser feature) | USB serial | 3D-printer-based lasers | ⚠️ Untested on hardware |
| **Smoothieware** | USB serial | K40 upgrades, Smoothieboard machines | ⚠️ Untested on hardware |
| **Custom G-code** | USB serial | Anything that takes G-code, with your own commands | ⚠️ Untested on hardware |
| **K40 / Lihuiyu M2 / M3 Nano** (LHYMICRO-GL) | USB (CH341) | Stock K40 CO₂ lasers | ⚠️ Needs hardware validation |
| **Moshiboard MS10105** | USB (CH341) | Older CO₂ lasers | ⚠️ Needs hardware validation |
| **NewlyDraw / Newly** (`0471:0999`) | USB (interrupt + bulk) | Older CO₂ lasers running NewlyDraw | ⚠️ Needs hardware validation |
| **BJJCZ / LMC galvo** (EZCad2 and BSL / DBK2JP boards) | USB | Fiber, UV and CO2 galvo markers | ⚠️ Untested on hardware by EtchRay · BSL CO2/fiber verified by CtrlBSL author |
| **LaserPecker 2** (its own USB protocol) | USB serial (CH340) | LaserPecker LP2 | ✅ Tested on hardware · Roller/Trolley still need work|

If you run EtchRay on any of the untested controllers, a report of how it went (good or bad) is very welcome. Please [open an issue](../../issues).

## Features

### Design

- **Canvas:** work-area bed with grid and rulers on all four sides, in millimetres or inches. Mouse-wheel zoom, middle/right-drag pan, zoom to fit (Ctrl+0) or to the selection (Ctrl+2). Positions count from the machine's origin corner.
- **Drawing tools:** Select, Edit Nodes, Line/Path, Rectangle (with corner radius), Ellipse, Polygon, Star, Text, Measure, and Position Laser (click to move the head). Hold Shift for squares and circles.
- **Corner, Trim, Knife and Dimension tools:**
  - **Corner:** click corners to round or chamfer each one with its own size. Rounded corners can be changed again, and size 0 makes them sharp.
  - **Trim:** delete a piece of outline back to the lines crossing it.
  - **Knife:** drag a line to split shapes in two.
  - **Dimension:** drag to place a labelled measurement on a tool layer, so it's never cut.
- **Guides:**
  - **Smart guides:** shapes snap into line with other shapes' edges and centres, the bed and ruler guides while you drag.
  - **Ruler guides:** drag them out of the rulers, and drag them back to remove.
- **Selection and transforms:**
  - Click, Shift+click or drag a box to select. Drag to move.
  - **Double-click a line** to take every shape joined to it end to end — touching corners, T-junctions and crossing outlines all count — then group it (Ctrl+G) or close it as one outline (right-click > **Close Shape**). Shift adds the run to the selection. This is the quick way to pick up an outline that arrived as separate lines from a DXF or SVG.
  - **Close Shape:** right-click a line and choose **Close Shape** (also in Tools) to repair an outline. The lines that touch are joined end to end, the shape is closed, and a gap is bridged with a straight line; a lone straight line is left as it is. Right-clicking one line works on the whole run that touches it.
  - Corner handles resize: proportional by default, Ctrl to stretch.
  - A rotate handle (Shift for 15° steps) and shear.
  - Exact X / Y / width / height with an aspect lock, rotate by any angle, mirror.
  - Arrow keys nudge 1 mm (Shift = 10 mm, Ctrl = 0.1 mm). Lock objects against moving, resizing or rotating.
- **Snapping:** to the grid and to other shapes' points, corners and centres.
- **Node editing:** drag points and Bézier handles, double-click an edge to add a point, delete points, round corners.
- **Warp:** Arch, Bulge, Taper / perspective, Wave, Bridge, Flag, Barrel, Tuna can, Title crawl, Rays and 3D rotate, with a live preview.
- **Live effects** (Shape tab): Offset, Round corners, Warp, Simplify and Smooth kept on a shape without changing it, adjustable, reorderable and removable at any time, then applied when final.
- **Simplify / Smooth:** fewer points and smooth curves for traced or imported art.
- **Copy Along Path:** repeat objects evenly around or along a shape, optionally rotated to follow it.
- **Arrange:**
  - Align (left / centre / right / top / middle / bottom), distribute, dock.
  - Make same width/height, draw order (to front/back, forward/backward), move to bed centre.
  - Grid and circular arrays.
  - Nesting: **true-shape** (parts tuck into each other's curves and notches, and small parts go inside holes; rotation in 90°, 45° or 15° steps) or fast bounding-box rows.
  - **Place on Each Slot** (batch engraving on a jig): draw slot outlines and use **Mark as Jig Slots**, or let the camera find the items on the bed. The design is copied onto every slot, centred and turned to match, and can be scaled to fit.
  - **Fit Into Box:** scale a design to fit inside a shape, centred.
  - **Split into Tiles:** cut a design bigger than the bed into a grid of tiles joined by dovetails or puzzle knobs, pulled apart and grouped so each can be cut on its own.
- **Parametric design** (Arrange → Parameters & Constraints):
  - Named parameters such as `thickness = 3`, which can be formulas using earlier ones (`slot = thickness + 0.2`).
  - Lock a shape's width or height (choosing which edge stays put), or the distance across or down between two shapes.
  - Values can be numbers or formulas. Change a parameter and everything that uses it updates; move a shape and the shapes locked to it follow.
  - Constraints show on the canvas as blue dimensions (View → Show Constraints).
- **Path tools:** weld/union, subtract, intersect, offset inward or outward, break apart, auto-join, close paths, reverse direction, delete duplicates, convert to path. Select open shapes, select the current layer, or invert the selection.
- **Text:**
  - Any installed font, with bold, italic and multi-line text. Text stores its rendered outline, so it displays and cuts correctly even without the font installed.
  - **Embed fonts in projects** (Settings → Fonts): optionally carry the font files used by text inside the `.etchray` file so text stays editable on Windows, Linux or macOS without installing the font. Fonts are loaded into EtchRay's memory only; only embed fonts whose licence allows redistribution.
  - Left/centre/right alignment, letter and line spacing, upper case.
  - Weld overlapping letters into one outline for script fonts.
  - Pair kerning (widen or tighten the gap between any two letters), a grid of every character the font has, and splitting text into one editable text per letter.
  - **EtchRay Single Line**, a built-in stroke font: letters are drawn as single lines rather than outlines, so text engraves in one quick pass (even on a Fill layer).
  - **Monogram** maker: a large surname initial between two smaller ones, with an optional circle, ring or diamond frame.
- **Barcodes:** QR codes (optionally with an empty square in the middle for a logo, using the strongest error correction so they still scan) and Code 128.
- **Makers** (Tools → Makers):
  - Finger-jointed boxes, closed or open-top, sized by inside or outside dimensions.
  - Any material thickness and finger width; every edge gets a whole, odd number of fingers.
  - Kerf compensation so joints fit snugly.
  - Living-hinge patterns with adjustable cut length, bridge and spacing.
  - Jigsaw puzzles: any size and number of pieces, knob size, rounded corners, and a new random cut with one click.
  - Involute spur gears from a tooth count and module, with a bore and keyway, optionally as a meshing pair (centre distance shown).
  - Signs and plaques: rectangle, rounded, oval or plaque shape, an engraved border, text that shrinks to fit, mounting holes, and an optional edge-lit acrylic base.
  - Packaging: tuck-end boxes, pillow boxes and envelopes, with the fold lines on a low-power Score layer.
- **Variable text:** `{serial}`, `{serial:0000}`, `{date}`, `{time}`, `{row}` and CSV columns such as `{Name}` in text and barcodes. It can auto-advance after each job.
- **Images:** brightness, contrast, gamma, invert, auto levels, sharpen and background removal; Sketch, Line Art and Edges effects turn photos into drawings; **Burn Preview** shows images dithered as the laser will burn them. Importing a picture asks how it'll be used (engrave it, engrave and cut round it, or cut its outline), with one-click background removal and a preview of the cut line. Trace a bitmap into smooth vector curves (corners kept sharp), or into single-stroke **centre lines** for line art; trace dark areas (with an automatic threshold) or an object on a plain background. **PixScan** places a photo of an item at true size using a printed marker sheet. Crop or clip an image to any shape. An **eraser** rubs out parts of a picture right on the canvas, by brush or by clicking a colour (a background, say) to clear it.
- **Photo to Lines:** redraw a photo as one spiral, rows of waves or stippled dots, as vectors that burn fast (also on galvos).
- **Shadow box:** split a picture into 2–8 stacked plates by brightness.
- **Shop tools:**
  - **Stencil bridges:** the middles of letters like O, A and B stay attached when cut from a sheet.
  - **Inlay:** a pocket and a matching insert, both adjusted for kerf, with optional clearance and a mirrored insert.
  - **Rubber stamp:** mirrors and inverts the design, adds a half-power shoulder around it and a cut line.
  - **Contour cut line:** an outline around shapes, text or images at any distance, for stickers, magnets and badges.
  - **Rhinestone templates:** holes along the outline, in two rows, or filled in a honeycomb.
  - **Lattice** (a grid of holes with solid bars), **knockout** (a recess for pieces to drop into), **hatch fill**, **pierce points** for thick material, and **shadow / 3D** (drop shadow, cast shadow, extrude).
- **Symmetry drawing** (View → Symmetry): shapes you draw are mirrored left–right, top–bottom or four ways, or repeated around a centre like a mandala, with a live preview.
- **Text on a curve:** arc text over or under a circle, or put text along any shape.
- **Art tab:**
  - Ready-made blanks: coasters, ornament, keychain, dog tag, luggage tag, bookmark, name plate.
  - A shape library of over 100 shapes in ten groups (squares, rectangles, polygons, triangles, circles, ellipses, hearts, stars, arrows and more), many with scalloped, wavy, zigzag, pinked or stamp edges.
  - 18 repeating borders sized to any length and height.
  - Product templates (T-shirt, bodysuit, mug wrap, tote, card, cushion) on a tool layer, to size a design on.
- **Curve-preserving booleans:** Weld, Subtract and Intersect keep curves as curves, so results are smooth and light.
- **Shape Builder:** click or drag across the areas where shapes overlap to merge them (Alt: delete them).
- **More live effects:** Radial repeat (petals and rosettes, optionally welded), Envelope (bend by a grid of handles), Blend (morph one shape into another in steps) and Clip to a shape; slow effects are worked out in the background so the window never freezes.
- **More imports:** EPS and PostScript (a built-in PostScript interpreter), legacy PostScript `.ai`, Windows metafiles (EMF / WMF) and Photoshop documents (PSD / PSB, the flattened picture).
  - A browsable, searchable folder of your own SVG, DXF, LightBurn and image files, with previews.
- **Editing:** cut, copy, paste at the cursor, paste in place, duplicate, group/ungroup, and full undo/redo with a clickable history list.

### Origin and coordinates

<a id="origin-and-coordinates"></a>

Positions are counted from the selected machine's **origin corner**, so the numbers in EtchRay match the machine's own coordinate system.

- **Settings → Count X and Y from** offers **Machine origin** (default), **Bottom left** and **Top left**.
- **Machine origin** follows the Origin corner in the selected machine's profile in **Devices**. A top-right origin (common on Ruida CO₂ machines) puts `(0, 0)` at the top-right corner: X counts left and Y counts down. A bottom-left origin puts `(0, 0)` at the bottom-left: X counts right and Y counts up.
- The cursor readout, rulers, grid, grid snapping, edit bar, selection origin marker and Move tab all use the same corner.
- Choosing Bottom left or Top left overrides the machine corner when you want fixed screen coordinates.
- The old Y-up setting is migrated automatically: explicit Top left stays Top left, and the default follows the machine origin.

### Layers and cut settings

- **Up to 255 colour layers.** Dimensions, jig slots and detected items go on hidden tool layers that are never sent to the laser, even in imported projects.
- **Modes:**
  - **Line:** cut or score along outlines. Holes are cut before outer shapes, and parts are ordered nearest-next.
  - **Fill:** raster-fill closed shapes (holes stay empty, and an outline drawn inside another is a hole too, so a fill stops at the next line), at any scan angle, with optional cross-hatching. **Offset fill** instead traces rings inward from the outline, which is much faster for thin text and outlines. A shape that isn't closed has no inside to fill, so it isn't filled: the Preview says how many shapes on the layer that is, and Check Design offers **Fix: Join** or **Fix: Close** for them.
  - **Fill + Line:** engrave the inside, then cut the outline.
  - **Image:** raster-engrave photos with Threshold, Ordered, Floyd–Steinberg, Atkinson, Jarvis or Stucki dithering, or Grayscale (power follows darkness on G-code machines).
- **Move objects between layers:** click a palette colour, or right-click the selection and choose **Move to Layer** (the layer they're on is highlighted).
- **Layer warnings:** a layer whose outlines won't close shows a red **!** next to its name. Click it to read what is wrong and press **Fix** there, or **Show** to zoom in on the exact spot.
- **Per-layer settings:** speed, min/max power, passes, line interval, scan both ways, overscan, air assist, output on/off, visibility, pulse frequency for galvos, edge contours for fill, and perforation (dashed cutting: cut length and gap).
- **Advanced settings:** kerf compensation, tabs/bridges (count, width, skip holes), lead-ins that start in the scrap, overcut so parts drop out cleanly, and laser on/off delays to pierce thick material (G-code machines).
- **Cut Box:** one click adds a rectangle (with a margin and optional rounded corners) around the design on its own last layer, to cut the piece free.
- **Cut library:** save layer settings by name and apply them to any layer.
- **Material test:** a LightBurn-style Cut Test and Engrave Test with horizontal and vertical sweeps over speed, power, passes and interval, Square, Heart, Skull, Alien, Diamond and Circle shapes, Fill (scan line), Fill (contour) and Image engraving, Add border to mark or cut out a border around the whole test, heading, labels and axis names with their own intensity and speed, and a live preview that updates with every change. Saved Cut and Engrave tests are kept separately with Default and named presets (Save as, Rename, Delete, Export one/all, Import), the last used test is reopened next time, and saved tests are included in settings export/import. The older speed × power, line-interval, focus and kerf patterns remain under **Material Test Old**.

### Preview and running jobs

- **Preview** (Alt+P): every burn, overscan and travel move drawn on the bed, with a progress scrubber and an estimated job time. **Play** simulates the job at 1× to 100× speed, showing the head, elapsed time and what it's doing. Scroll to zoom, drag to move around, and double-click (or **Fit view**) to show the whole job; tick **Fill window** to make the preview cover the whole EtchRay window.
- **Rotary preview:** with Rotary enabled, the job is shown wrapped around a cylinder that turns with playback and scrubbing. Left-drag turns the cylinder, right-drag pans the view, wheel zooms. Only the rotary work area is previewed. Works in Lines and Realistic modes.
- **Show Cut Order** (View menu): each cut numbered on the design in the order it runs, with its start point, an arrow for its direction and the moves between cuts. The **Cut start** tool sets where a shape's cut starts (click its outline) and which way it runs (Shift+click).
- **Realistic preview:** the job burned into birch plywood, walnut, slate, black anodised or acrylic, clear acrylic, leather or cardboard. Darkness follows each layer's power, speed and passes.
- **Frame** the job's outline with the laser off. On machines that support it, you can also frame with the laser on at very low power. Galvos frame with the red pointer.
- **Start, Pause, Resume, Stop**, with progress, elapsed/total time and local completion time while the job is sent or run; Ruida and galvo show running time instead of fake progress.
- **Cut selected graphics only,** or the whole design.
- **Run in Sections** (Laser menu): for designs taller than the bed on lasers with a pass-through slot. Each band is moved to the top of the bed and run on its own, with optional registration crosses to line up the material after feeding it forward.
- **Move tab:** live head position, jog buttons, jog distance and speed, go to X/Y, home, go to origin, unlock (GRBL).
- **Console** (G-code machines): send raw commands and see the replies.
- **Production queue**: several designs, each with a number of copies, burned one after another.
- **Machine Settings** (GRBL): read the controller's `$$` settings with descriptions, edit them, write back only what changed, and export or import them as a file.
- **Macros:** one-click buttons that send your own G-code, for example LaserPecker's red-dot and electric-stand commands.
- **Rotary** (Laser panel checkbox; detailed setup in Laser → Rotary Setup, Ctrl+Shift+R):
  - Check **Rotary** to open the quick **Rotary work area** section: workpiece diameter or circumference (auto-updating), workpiece height, direction (Horizontal/Vertical) and two orientations per direction (Left to right/Right to left, Top to bottom/Bottom to top).
  - The canvas always shrinks to the rotary work area: Horizontal shows workpiece height across and circumference vertically; Vertical swaps them. Light dotted centre and quarter lines help align images and text.
  - **Preview** shows a turning cylinder with the burned result; left-drag turns it, right-drag moves the view. Jobs, framing and saved G-code are clipped to the work area so nothing outside is burned.
  - Roller or chuck rotaries that replace the Y axis; jobs and framing are scaled so the design wraps the object at true size.
  - A-axis output for 4-axis GRBL boards, or Z-axis output for rotaries wired to the controller's Z stepper (common for chucks on diode lasers).
  - "Rotate once" for calibration, plus a warning when a design is taller than the object's circumference.
  - Not available for galvos or the LaserPecker 2 yet.
- **Remote monitoring** (Settings → Remote monitoring): a page for any phone or computer on your network.
  - Shows the machine, job progress, elapsed and recalculated remaining time, position and the live camera.
  - Pause, Resume and Stop buttons.
  - PIN-protected, and off by default.
  - The page vibrates and beeps when a job finishes.

### Machine profiles

- **Device list:** keep any number of machines and switch between them from the Laser panel. Each remembers its controller, connection, work area, origin corner, speeds and macros.
- **Import LightBurn device files** (`.lbdev`, `.lbzip`): the work area, origin, baud rate, port, full-power S value, start/end G-code, M7 air assist, DTR, home-on-connect and macros all carry over.
- **Find My Laser:** choose USB or network, scan the local subnet or an IP range by controller type (Other, GRBL / G-code, Ruida), and only report devices that actually answer. Network G-code controllers connect over TCP with a host and port; a FluidNC web interface on port 80 is recognised through its `[ESP800]` reply and confirmed on Telnet port 23 when it answers.
- **Send to Farm:** hand the current design to the farm server; it plans each machine (fit, estimate, preview) using the machine’s bed and origin corner, and queues the jobs once you confirm, using a per-user API token from the farm console.
- **Export and import EtchRay device files** (`.erdev`, older `.bcdev` still opens): the selected machine, a ticked subset, or the whole list, with every setting, to move to another computer, the farm, or keep as a backup.
- **G-code options:** start/end G-code added to every job, M7 instead of M8 for air assist, DTR on or off, home on connect.

### External tools

- **boxes.py:** **External Tools → boxes.py** opens the public [boxes.py](https://boxes.hackerspace-bamberg.de/) generator in your browser. EtchRay is not associated with boxes.py; we are simply fans of their work and take no credit for it. boxes.py is GPL-3.0-or-later, by Florian Festi and contributors. To use a box, download the SVG from their site and import it with **File → Import**.

### Files

**Your work is safe:**
- Unsaved changes are backed up every minute; after a crash, EtchRay offers to restore them.
- Saves are atomic, so a crash mid-save never corrupts a project.
- Closing with unsaved changes asks first.
- **File → Open Recent** lists your last 10 projects.

| Format | Open / import | Save / export |
|---|---|---|
| EtchRay project (`.etchray`, JSON with embedded images) | ✅ | ✅ |
| LightBurn project (`.lbrn2`, `.lbrn`) | ✅ Layers, shapes, groups, paths, images, editable text | - |
| LightBurn device (`.lbdev`) | ✅ As machine profiles | - |
| RDWorks project (`.rld`, RDWorks V8) | ✅ Layers (colour, speed, power, output, scan interval), lines and curves, text outlines, pictures, groups | - |
| LaserPecker Design Space project (`.lp2`) | ✅ Shapes, paths, editable text, pictures, groups, hidden objects (on hidden layers); Fill / Picture / Line / Cut layers with depth, power, passes and resolution | - |
| SVG | ✅ Colours map to layers; text becomes outlines | ✅ |
| DXF | ✅ Lines, polylines with arcs, circles, arcs, ellipses, splines; units honoured | ✅ Polylines in mm, one DXF layer per EtchRay layer, in its colour |
| PDF | ✅ Vector paths from the first page (colours pick layers); text and images are reported, not imported | - |
| Adobe Illustrator (`.ai`, CS and later) | ✅ Same as PDF | - |
| PNG, JPG, BMP, GIF, TIFF, TGA, WebP | ✅ | - |
| G-code (`.gcode`, `.nc`, `.gc`) | ✅ Laser-on moves as lines; one layer per power | ✅ For G-code machines |
| HPGL (`.hpgl`, `.plt`) | ✅ Pen-down lines; one layer per pen | - |
| Ruida job (`.rd`) | ✅ Cut lines per layer | - |

You can also drag files onto the window to import them.

### Camera

- Live webcam overlay on the bed, for placing designs on the material.
- Four-point alignment: mark a target with the laser, then click its corners.
- **Detect items:** finds the items laid on the bed (lighter or darker than it, at any angle) and outlines each as a slot for Place on Each Slot.

## Help

- **[Online user manual](https://etchray.com/manual.html)** — browsable guide with every chapter and feature, including network discovery, rotary, origin, updates and the farm.
- **[User manual (PDF)](docs/manual/EtchRay-User-Manual.pdf)** — the same illustrated guide for offline reading, included with the packaged builds.
- **[Changelog](CHANGELOG.md)** — what changed in each version.
- **Check for updates** — in the Help menu, or automatically on startup (can be turned off in Settings → Updates); offers to install the update the same way EtchRay was installed.
- **[Contributing](CONTRIBUTING.md)** — branch workflow, coding expectations and how to send changes.
- **[Issues](https://github.com/waltersenekal/EtchRay/issues)** — bug reports and feature requests.

## Getting started

Prebuilt packages for **Windows** 10 and 11 and **Linux** are published on the [Releases page](https://github.com/waltersenekal/EtchRay/releases/latest). Windows releases include an installer (`EtchRay-<version>-windows-x86_64-setup.exe`) and a portable zip. Linux releases include a portable `.tar.gz`, a Debian/Ubuntu `.deb`, an AppImage, a single-file `.flatpak` bundle and the EtchRay Farm server bundle; the farm server is also published as a Docker image at `ghcr.io/waltersenekal/etchray-farm` (see [GitHub Packages](https://github.com/waltersenekal?tab=packages&repo_name=EtchRay)). The source builds on all three platforms, and the Linux build is tested on Ubuntu 22.04.

**macOS downloads are temporarily paused.** GitHub-hosted macOS runners are capacity-constrained and release jobs kept timing out waiting for one, so prebuilt macOS app/DMG downloads are not attached to releases for now. macOS users can build locally from source with the Xcode command-line tools and `sh scripts/macos-app.sh` (see below); prebuilt macOS downloads will return when GitHub has enough macOS capacity.

### Requirements

- **Rust** 1.96 or newer (latest stable recommended). Install it from [rustup.rs](https://rustup.rs).
- **Windows:** the *Desktop development with C++* workload from the Visual Studio Build Tools. It includes the Windows SDK, which EtchRay uses to embed its icon.
- **Linux (Ubuntu / Debian):** a C compiler, `pkg-config`, and the development files for udev (serial ports), clang (the camera bindings) and the keyboard / windowing libraries:

  ```bash
  sudo apt install build-essential pkg-config libudev-dev libclang-dev libxkbcommon-dev libv4l-dev
  ```

  To use a laser over USB without root, add yourself to the `dialout` group (`sudo usermod -aG dialout $USER`, then restart; logging out isn't always enough).
- **macOS:** the Xcode command line tools (`xcode-select --install`).

### Build and run

```bash
git clone <this repository's URL>
cd EtchRay
cargo run -p etchray --release
```

The executable ends up at `target/release/etchray.exe` (Windows) or `target/release/etchray` (macOS and Linux).

On Windows the exe is self-contained: copy `etchray.exe` to any 64-bit Windows 10 or 11 PC and run it. Rust, Visual Studio and the Visual C++ Redistributable are not needed there (the C runtime is built in; see `.cargo/config.toml`). If it can't start, it shows why and writes `crash.log` to `%APPDATA%\EtchRay\data`. If the graphics driver doesn't support DirectX 12 or Vulkan it switches to OpenGL by itself; set `ETCHRAY_RENDERER=gl` to use OpenGL from the start. The packaged zip also contains the illustrated PDF user manual and the changelog.

**macOS app:** to get a `EtchRay.app` you can double-click, keep in Applications and the Dock, and that opens without a Terminal window, run:

```bash
sh scripts/macos-app.sh
```

It builds EtchRay and puts the app in `target/release/EtchRay.app`. Drag it to Applications. The first time it uses the camera, macOS asks whether **EtchRay** may use it.

**Windows zip:** to build the 64-bit Windows version and pack it into a zip you can hand out, run:

```bash
sh scripts/windows-zip.sh
```

On Linux or macOS it cross-compiles with [cargo-xwin](https://github.com/rust-cross/cargo-xwin), which needs clang and downloads the Microsoft C runtime and Windows SDK on the first run; on Windows it uses a normal `cargo build`. The zip ends up in `dist/EtchRay-<version>-windows-x86_64.zip`, with `etchray.exe`, the README, licence and build information.

To wrap that zip in the Windows installer wizard (Install for me only or Install for all users under Program Files, Start menu/desktop shortcuts, optional `.etchray` association and uninstaller), install [Inno Setup](https://jrsoftware.org/isinfo.php) 6 or newer, then run:

```bash
VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
python3 scripts/windows-installer.py --version "$VERSION" --zip "dist/EtchRay-$VERSION-windows-x86_64.zip"
```

It writes `dist/EtchRay-<version>-windows-x86_64-setup.exe`. The release workflow builds both the installer and the portable zip.

The Windows installer and zip are unsigned, so Windows SmartScreen may warn on first run.

**Linux packages:** after `cargo build --release -p etchray`, build the portable archive, `.deb`, AppImage or Flatpak bundle:

```bash
python3 scripts/package.py --platform linux --version "$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)" --binary target/release/etchray
sh scripts/linux-deb.sh
sh scripts/linux-appimage.sh
sh scripts/linux-flatpak.sh
```

The `.deb` installs `etchray` with its application-menu entry, icons, documentation and a desktop shortcut for the installing user; install it with `sudo apt install ./dist/EtchRay-*-linux-x86_64.deb`. The AppImage runs without installation and carries its desktop integration. The single-file Flatpak bundle is built from `packaging/flatpak/com.etchray.EtchRay.yml`; install it with `flatpak install --user ./dist/EtchRay-*-linux-x86_64.flatpak` (it pulls the Freedesktop 26.08 runtime from Flathub). Building it needs `flatpak` and `flatpak-builder` (or the `org.flatpak.Builder` app), the Freedesktop 26.08 runtime/SDK from Flathub, and the `org.freedesktop.Sdk.Extension.rust-stable` and `org.freedesktop.Sdk.Extension.llvm22` extensions. The bundle grants network and device access so USB serial lasers, cameras and Ethernet controllers work; user-installed fonts are exposed read-only. Regenerate `packaging/flatpak/cargo-sources.json` from `Cargo.lock` with `flatpak-cargo-generator.py` when dependencies change.

EtchRay has no telemetry and does not contact an EtchRay server. It uses the network only for a laser controller you configure (for example Ruida over Ethernet or a network G-code bridge), to check GitHub for a newer release when update checks are enabled, and for the optional remote-monitoring page on the local network. See [PRIVACY.md](PRIVACY.md) for the details.

**Linux desktop icon:** Wayland compositors don't take a window's icon from the program itself; they look for a `.desktop` file whose name matches the window's app id. EtchRay installs that entry and the theme icons **automatically on the first launch**, so the panel and task bar show the EtchRay icon without any setup. If a placeholder still appears, run `./target/release/etchray --install-desktop` once — it writes the entry and exits without opening a window, so it also works on a PC where the graphics driver can't start EtchRay. Set `ETCHRAY_NO_DESKTOP_INSTALL=1` to keep EtchRay from writing a menu entry of its own (packaged installs are detected and left alone). `--uninstall-desktop` removes the entry and icons again; `sh scripts/linux-desktop.sh` does the same from a source checkout and takes `--uninstall`.

### Platform notes

| | Windows | macOS | Linux |
|---|---|---|---|
| Settings, `crash.log`, `startup.log` | `%APPDATA%\EtchRay\data` | `~/Library/Application Support/EtchRay` | `~/.local/share/etchray` |
| USB laser ports look like | `COM3` | `/dev/cu.usbmodem…`, `/dev/cu.usbserial…` | `/dev/ttyACM0`, `/dev/ttyUSB0` |
| USB laser access | works as is (CH340 / CP210x boards may need the maker's driver) | works as is | join the `dialout` group (see above) |
| Camera | works as is | allow camera access when macOS asks (for **EtchRay.app**; started from Terminal, macOS asks for **Terminal**) | works as is |

USB Find My Laser, file import and the camera have been checked on all three. Network discovery and TCP G-code probing are covered by automated tests and simulated controllers; confirm them on your own LAN before relying on them. Galvo boards and K40/Lihuiyu boards need the WinUSB driver on Windows (see below).

## Connecting your laser

Open **Devices** in the Laser panel (or from the toolbar) and add your machine: **Find My Laser** asks **USB** or **Network**. USB finds lasers plugged in by USB (GRBL, Marlin, Smoothieware, Ruida and LaserPecker) and sets the port and baud rate, plus the work area for GRBL boards (from their `$130` and `$131` settings). Network scans the local subnet using the real netmask or an IP range, with a controller type list starting with **Other**, then **GRBL / G-code**, then **Ruida**; GRBL/Other accept a port list or an all-ports search with a warning. Only real replies are reported. **Create Manually** walks through controller, connection, size and origin step by step, with **Read from machine** to fetch the work area. Select the machine in the list, then click **Connect**. Set **Laser spot** to the focused beam's width: fill previews draw each scan line or contour at that width, so what you see is how wide the burn will be. **Fill spacing** chooses between each layer's interval and an overlap percentage worked out from the spot (25 % overlap = spacing of 75 % of the spot). **Scanning offset** shifts each fill or image scan line along its travel direction (mm) to compensate for bidirectional ghosting; lines and offset fills are unchanged, and the preview shows the design.

<details>
<summary><b>Ruida (most CO2 lasers)</b></summary>

1. Choose **Ruida**, then pick your board model. *RDC644x / 654x* covers most current controllers, including the RDC6445G.
2. **Ethernet:** enter the controller's IP address (shown on its panel under the network settings). Your PC must be on the same network. **USB:** choose its COM port.
3. Set the **origin** to match your machine's home corner. Most CO2 machines home top-right.
4. Click **Connect**. EtchRay reads the work area from the controller.

</details>

<details>
<summary><b>GRBL, xTool, Marlin, Smoothieware or custom G-code (diode lasers and hobby machines)</b></summary>

1. Choose **G-code**, then the firmware (pick **xTool (USB)** for the D1 family).
2. Pick the **serial port** and **baud rate** (usually 115200).
3. Set the **full-power S value**: GRBL and xTool `$30` are usually 1000, Marlin uses 255, Smoothieware uses 1.
4. Set the work area (or click **Read from machine** to take it from the controller's `$130` and `$131`) and the origin corner. Most of these machines home bottom-left.
5. Optional: add start/end G-code, macros, M7 air assist, or turn DTR off if the board shouldn't reset when the port opens.

For GRBL, make sure laser mode is enabled (`$32=1`) so the laser switches off during travel moves. xTool D1 boards ignore `$J=` jogs, poll position only while idle with a line `?`, and only run queued motion after `M2`; EtchRay's xTool firmware handles those quirks and does not read or write `$` settings on it.

</details>

<details>
<summary><b>LaserPecker LP2 Plus (and other machines with a LightBurn <code>.lbdev</code> file)</b></summary>

1. Download the device file from the manufacturer. For the LP2 Plus that's *LP2 Plus Regular Mode.lbdev* from LaserPecker's support site.
2. Close the manufacturer's own software so the USB port is free.
3. In **Devices**, click **Import…** and choose the file.
4. Pick your **serial port** (the file contains the manufacturer's port, which may differ on your PC), then **Connect**.
5. Use the macro buttons in the Laser or Console tab for machine functions: Regular Mode, Red Dots, Raise / Lower the Electric Stand.

On the LP2 Plus, the laser only starts firing at about S130 of 255, so powers below about 51% won't mark.

</details>

<details>
<summary><b>LaserPecker 2 (LP2)</b></summary>

The LP2 doesn't speak G-code, so it has its own controller type instead of a device file.

1. Close the LaserPecker app so the USB port is free. On Windows the LP2 needs the CH340 driver.
2. In **Devices**, use **Find My Laser** (it recognises the LP2), or **Create Manually** and choose **LaserPecker 2** and its serial port.
3. Under the machine's details in **Devices** are the LP2's own settings (electric roller and its mode, beep, touch buttons, engraving direction, free mode and so on). When EtchRay connects it reads them from the LP2 and writes the same values straight back, as the LaserPecker app does (the LP2 beeps). If you changed any in Devices while disconnected, your choices are written instead. While connected, a change is sent straight away.
4. Layer speeds are shown as **depth** (1-100 %), like the LaserPecker app: deeper is slower. Power is the layer's max power.
5. **Frame** traces the job's outline with the LP2's preview light for 15 seconds (or until **Stop**). While it's lit, moving the design or changing the selection frames it again after half a second. **Frame centre** points the light at just the middle of the job, for lining it up. With the roller on, once the frame is lit, **Roll preview** turns the roller so the frame runs along the whole job and **Stop rolling** holds it still. With the electric roller on, the LP2 only engraves pictures, so line layers are sent as a picture of their lines, and only one layer can be engraved at a time.
6. Line layers are sent as G-code; Fill and Image layers are sent as a bitmap at the LP2's 1K, 1.3K or 2K resolution: Image layers choose it from a Resolution drop-down, and Fill layers use the one nearest their line interval. The machine runs the passes itself. A job with several layers runs them one after another.

**Pause**, **Resume** and **Stop** work as in the LaserPecker app. With the roller on, if the LP2 doesn't report the roller as connected, the Console tab says so (the job still runs, as in the LaserPecker app), and the LP2's temperature alarm or a failed job is shown.

</details>

<details>
<summary><b>K40 / Lihuiyu M2 / M3 Nano (LHYMICRO-GL)</b></summary>

1. On Windows, bind the K40's CH341 USB board (`1a86:5512`) to **WinUSB** (for example with [Zadig](https://zadig.akeo.ie/)). Close K40 Whisperer, MeerK40t and LaserDRW first: only one program can hold the board. On Linux, add a udev rule for `1a86:5512` or run as root.
2. Choose **K40 / Lihuiyu M2/M3 Nano**, set its work area (usually about 300 × 200 mm), and connect. The board reports no position, so click **Home** (or keep **Home when connecting** ticked) before moving or running a job.
3. **M2 Nano power is set on the machine's knob.** The stock M2 Nano has no software power control; layer power above 0 fires the laser and 0 keeps it off. Speed works up to 140 mm/s.
4. **M3 Nano (purple board) hardware PWM:** tick **M3 Nano** under the controller settings; for firmware 2024.01.18g or newer also tick **Hardware PWM** and set the max power percentage (default 30 %). EtchRay sends the M3 `AT1 m n` power command before each layer, scaling layer power under that maximum. Leave PWM off for older M3 revisions (they behave like an M2+); this path still needs hardware validation, and setting the maximum too high can damage a tube.
5. Set each layer's speed, then **Frame** traces the outline with the laser off, as on the other gantry controllers.

K40/Lihuiyu support uses the open-source [Tlaku](https://github.com/jahziel1/tlaku) Lihuiyu driver (MIT) and MeerK40t protocol work; see `crates/er-k40` and `NOTICE`. It is tested against the simulated board and needs hardware validation — please report how it goes.

</details>

<details>
<summary><b>Moshiboard MS10105</b></summary>

1. On Windows, bind the Moshiboard's CH341 USB board (`1a86:5512`) to **WinUSB** (for example with [Zadig](https://zadig.akeo.ie/)). Close LaserDRW, CorelLaser and MeerK40t first: only one program can hold the board. On Linux, add a udev rule for `1a86:5512` or run as root.
2. Choose **Moshiboard (MS10105)**, set its work area (commonly about 330 × 210 mm), and connect. The board reports no position, so click **Home** (or keep **Home when connecting** ticked) before moving or running a job.
3. **Power is set on the machine's knob.** Moshiboards have no software power control; layer power above 0 fires the laser and 0 keeps it off. Each layer is sent as its own program with its speed, up to 256 mm/s. `Flip X`, `Flip Y` and `Swap X/Y` are available under the controller settings if the axes are mirrored or rotated.
4. Set each layer's speed, then **Frame** traces the outline with the laser off.

Moshi support ports the protocol and program builder from [MeerK40t](https://github.com/meerk40t/meerk40t) (MIT); see `crates/er-moshi` and `NOTICE`. Pause/resume is not supported by the protocol yet. It is tested against a simulated board and needs hardware validation — please report how it goes.

</details>

<details>
<summary><b>NewlyDraw / Newly (0471:0999)</b></summary>

1. On Windows, bind the Newly controller's USB device (`0471:0999`) to **WinUSB** (for example with [Zadig](https://zadig.akeo.ie/)). Close NewlyDraw and MeerK40t first: only one program can hold the device. On Linux, add a udev rule for `0471:0999` or run as root.
2. Choose **NewlyDraw / Newly**, set the work area (commonly about 310 × 220 mm, but machines vary), and connect. The board reports no live position or job status, so click **Home** (or keep **Home when connecting** ticked) before moving; EtchRay tracks the last commanded position and reports a job finished once the transfer is accepted.
3. **Power:** layer power scales under **Max power** (default 20 %, a conservative starting point; raise it for your tube). **PWM** (PL, kHz) and cut/move currents are optional and under the controller settings. `Flip X`, `Flip Y` and `Swap X/Y` are available if the axes are mirrored or rotated.
4. Set each layer's speed (mm/s) and power, then **Frame** traces the outline with the laser off. Vector and Fill layers are sent as vectors; raster scanline output is not implemented yet. Pause/Resume/Stop send the protocol's `ZT`/`ZG`/`ZQ` commands.

Newly support ports the protocol, USB transfer and command builder from [MeerK40t](https://github.com/meerk40t/meerk40t) (MIT; Newly protocol documentation by Betaeta and Lynxis); see `crates/er-newly` and `NOTICE`. It is tested against a simulated transport and needs hardware validation — please report how it goes.

</details>

<details>
<summary><b>Galvo (BJJCZ / EZCad2 and BSL / DBK2JP boards)</b></summary>

1. On Windows, a **BJJCZ / EZCad2** board needs its EZCad driver replaced with **WinUSB** using [Zadig](https://zadig.akeo.ie/); EZCad won't be able to use the board until you switch the driver back. A **BSL / SeaCAD DBK2JP** board uses its stock Cypress CYUSB3 driver and needs no driver swap.
2. Choose **Galvo**, then the **controller board** (Auto detects either a BJJCZ/EZCad2 or BSL/DBK2JP board), your laser source (Fiber, CO2 or UV), and enter the **lens field size**. The work area follows it.
3. Adjust the flip/swap orientation if your marks come out mirrored or rotated, and the laser delays if corners burn too much or too little.
4. If a known square comes out the wrong size or distorted, open **Galvo calibration** under the controller settings. Use **Add / reset test pattern** to place a calibration square (field size − 10 mm) with a thirds grid and centre cross on the **Calibrate** layer, then follow the built-in **Calibration procedure**: scale first (measure the marked square and use **Apply scale**), then offset, barrel/pincushion and trapezoid. Calibration changes apply live while connected.
5. Under **Red pointer and start input**, choose the EZCad2 output port and polarity wired to the red pointer (or disable it), and optionally assign the foot pedal/start signal input port and polarity. With a start input configured, the first pedal press frames the design, the second press marks it, and after the job finishes the next press frames again. The Laser tab also has a direct **Red pointer: on/off** button.
6. Set each layer's **frequency** in the Cut Settings editor.
7. **Frame** traces the job with the red pointer.

BSL/DBK2JP support is new and uses [CtrlBSL](https://github.com/gamerpaddy/CtrlBSL) by gamerpaddy (WTFPL; see `crates/er-bsl` and `NOTICE`). CO2 and fiber output are verified by its author; UV, green, YAG and MOPA output are unverified, and pause/resume is not supported on BSL boards yet. Treat the first run on a new board as a bench test.

</details>

## Keyboard shortcuts

The most used shortcuts are below; the full list is in the [online manual](https://etchray.com/manual.html#files).

| Action | Shortcut |  | Action | Shortcut |
|---|---|---|---|---|
| New / Open / Save | Ctrl+N / Ctrl+O / Ctrl+S |  | Select tool | Esc |
| Save as | Ctrl+Shift+S |  | Edit nodes | N |
| Import | Ctrl+I |  | Line / path | L |
| Undo / Redo | Ctrl+Z / Ctrl+Y |  | Rectangle | R |
| Cut / Copy / Paste | Ctrl+X / Ctrl+C / Ctrl+V |  | Ellipse | E |
| Paste in place | Ctrl+Shift+V |  | Polygon | P |
| Duplicate | Ctrl+D |  | Star | S |
| Select all / Invert selection | Ctrl+A / Ctrl+Shift+I |  | Text | T |
| Group / Ungroup | Ctrl+G / Ctrl+Shift+G |  | Measure | M |
| Weld (union) | Ctrl+W |  | Nudge 1 mm (Shift 10, Ctrl 0.1) | Arrow keys |
| Offset | Alt+O |  | Delete | Del |
| Bring forward / Send backward | PgUp / PgDn |  | Zoom to bed | Ctrl+0 |
| Bring to front / Send to back | Shift+PgUp / Shift+PgDn |  | Zoom to selection | Ctrl+2 |
| Preview | Alt+P |  | Rotary setup | Ctrl+Shift+R |

## Project structure

EtchRay is a Cargo workspace. Everything except the app itself is a standalone library with its own tests, so the drivers and file importers can be reused in other projects.

| Crate | Purpose |
|---|---|
| [`er-geom`](crates/er-geom) | Geometry on top of `kurbo`: outlines, flattening, hit testing, booleans and offsets (via `geo`), node editing, fillets |
| [`er-doc`](crates/er-doc) | Document model: shapes, layers, groups, undo history, project files, editing operations, nesting, variable text, and finding or repairing outlines that won't close |
| [`er-raster`](crates/er-raster) | Image decoding, adjustments, resampling, dithering, tracing |
| [`er-io`](crates/er-io) | LightBurn / RDWorks / LaserPecker / SVG / DXF / image import, `.lbdev` device files, SVG export, fonts and text outlines, barcodes, CSV |
| [`er-job`](crates/er-job) | Job builder: kerf, tabs, lead-ins, ordering, fills, overscan, image rasterising, grayscale, time estimates |
| [`er-ruida`](crates/er-ruida) | Ruida driver: per-model byte scrambling, job encoding, UDP and USB links, machine control |
| [`er-grbl`](crates/er-grbl) | G-code driver: generation for each dialect, response parsing, streaming, machine control |
| [`er-galvo`](crates/er-galvo) | Galvo (BJJCZ/LMC) driver: command lists, job encoding, USB, machine control |
| [`er-lp2`](crates/er-lp2) | LaserPecker 2 driver: framing, job files (G-code and bitmap), upload, preview, status |
| [`er-camera`](crates/er-camera) | Webcam capture and perspective alignment |
| [`etchray`](crates/etchray) | The desktop app (egui / eframe) |
| [`etchrayd`](crates/etchrayd) | EtchRay Farm server and browser console backend |

## Development

```bash
cargo test --workspace                     # run all tests
cargo clippy --workspace --all-targets     # lint
cargo run -p etchray                     # debug build (dependencies are still optimised)
```

The controller drivers are tested against simulated controllers: a fake Ruida on a local UDP socket, a fake GRBL serial link and a fake galvo USB board. So most of the stack can be worked on without a laser attached.

The app icon is vector art in [`assets/brand/etchray.svg`](assets/brand/etchray.svg).
`scripts/render-icon.sh` renders it to `assets/icons/`, and [`crates/etchray/build.rs`](crates/etchray/build.rs) embeds those PNGs in the executable at build time.

Contributions are welcome from anyone. **Open pull requests against the current release branch (`release/V0_3_7`), never against `main`** — `main` only ever receives the release branch, at release time. [CONTRIBUTING.md](CONTRIBUTING.md) explains the branch model, what a pull request description must contain, and what testing evidence to include.

### Releases

`main` is the stable line; there is always exactly one open release branch (currently
`release/V0_3_7`), and only that branch is merged into `main`. **That merge is the release**:
GitHub Actions tags the commit, builds Windows and Linux (including the EtchRay Farm bundle), and
publishes the GitHub release with the archives and checksums. The version bump, changelog entry and rebuilt PDF manual go into the
release-branch pull request beforehand, so no automation commits to `main`. Prebuilt macOS
app/DMG downloads are temporarily paused because GitHub-hosted macOS runners have been
capacity-constrained; macOS users build locally with `sh scripts/macos-app.sh`. They will return
when GitHub capacity allows. See [`docs/RELEASING.md`](docs/RELEASING.md) for the workflow,
version rules and the repository settings it needs.

## Roadmap

- [ ] Hardware validation of Ruida over USB, the G-code (including xTool) and galvo drivers, and the camera overlay
- [ ] Read and use speed limits and spot sizes from controllers other than GRBL (Ruida, galvo, LaserPecker), and improve the UX around capped speeds; needs testing on real machines. GRBL's X/Y max rates (`$110`/`$111`) already cap speed settings, but GRBL does not report the laser dot size, so it is entered by hand.
- [x] Rotary attachments (roller and chuck)
- [x] Box and living-hinge generator
- [x] Remote monitoring from a phone
- [ ] Speed compensation for rotary moves, and galvo rotary
- [ ] Camera lens-distortion calibration
- [x] True-shape nesting
- [x] Warp/deform tools
- [ ] Print-and-cut
- [ ] Galvo hatch fills, lens correction files and rotary
- [x] Prebuilt downloads for Windows and Linux
- [x] Linux `.deb`, AppImage and Flatpak bundle packages alongside the portable archive
- [ ] Hardware validation of the BSL / DBK2JP galvo driver, K40 / Lihuiyu M2/M3 Nano driver (including M3 hardware PWM), Moshiboard driver and Newly driver
- [ ] More controllers (Trocen, TopWisdom, EZCad3), if their protocols become publicly documented

## Safety

Laser cutters and engravers can cause fires, burns and permanent eye damage, and some materials (PVC and vinyl, for example) give off toxic or corrosive fumes.

- **Never leave a running laser unattended.**
- Keep the lid closed and wear eye protection rated for your laser's wavelength.
- Make sure exhaust and air assist are running, and keep a suitable fire extinguisher close by.
- Check what you're about to cut: use **Preview** and **Frame** before every job.

EtchRay is provided "as is", without warranty of any kind. You are responsible for the safe operation of your machine.

## Acknowledgements

EtchRay's controller support is built from publicly available documentation and open-source work. Thanks to:

- [DnG-Crafts](https://github.com/DnG-Crafts) and the BurnCraft contributors, whose original codebase EtchRay is built on.

- [MeerK40t](https://github.com/meerk40t/meerk40t): its Ruida, galvo, Lihuiyu (K40), Moshiboard and Newly drivers were an invaluable protocol reference (portions are adapted under MIT; see `NOTICE`).
- [balor](https://gitlab.com/bryce15/balor): open-source BJJCZ galvo work.
- [CtrlBSL](https://github.com/gamerpaddy/CtrlBSL) by gamerpaddy: BSL/SeaCAD DBK2JP galvo protocol and Rust driver (WTFPL), vendored as `crates/er-bsl`.
- [Tlaku](https://github.com/jahziel1/tlaku): its Rust Lihuiyu M2 Nano driver (MIT) is adapted and vendored as `crates/er-k40`.
- [KizamuBeam](https://github.com/KizamuBeam/kizamubeam) (GPL-3.0-or-later): its discovery-probe safety rules, FluidNC web discovery and SD/flash upload-and-run flow, xTool D1 firmware handling, scanning-offset idea, work-offset-aware bounds check, visibility-vs-output distinction, Ruida scan-layer encoding and keep-awake approach informed the corresponding EtchRay changes (see `NOTICE`); its xTool details credit [OpenBurn](https://github.com/SJLS27/openburn) (MIT).
- Betaeta and [Lynxis](https://github.com/lynxis/laserusb): Newly protocol documentation and measurements used by MeerK40t.
- [DeepSeek](https://www.deepseek.com/): AI coding assistant used by the maintainer during EtchRay development.
- The EduTech Wiki's *Ruida* protocol page.
- The [GRBL](https://github.com/gnea/grbl), [Marlin](https://marlinfw.org) and [Smoothieware](https://smoothieware.org) documentation.
- The Rust libraries EtchRay is built on, including [egui](https://github.com/emilk/egui), [kurbo](https://github.com/linebender/kurbo), [geo](https://github.com/georust/geo), [usvg](https://github.com/linebender/resvg), [tiny-skia](https://github.com/linebender/tiny-skia), [image](https://github.com/image-rs/image), [serialport](https://github.com/serialport/serialport-rs), [rusb](https://github.com/a1ien/rusb) and [nokhwa](https://github.com/l1npengtul/nokhwa).

### Why EtchRay is a separate project

EtchRay began as a fork of BurnCraft and later diverged into its own project, with its own name, release cadence and direction. Upstream changes are still credited here, and useful ones are merged by hand. None of this is a criticism of the original project — its authors did the hard early work, and their GPL-3.0 licensing is what makes this fork possible.

**Trademarks:** EtchRay is an independent project. It is not affiliated with or endorsed by Ruida Technology, LaserPecker, JCZ Technology, LightBurn Software or any other manufacturer. Product names are used only to describe compatibility.

## License

EtchRay is free software: you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, either version 3 of the License, or (at your option) any later version. See [LICENSE](LICENSE).

EtchRay is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE. See the GNU General Public License for more details.

Some code comes from other open-source projects under their own licences, which are compatible with the GPL; see [NOTICE](NOTICE). Unless you explicitly state otherwise, any contribution you submit for inclusion in EtchRay is licensed under the GPL-3.0-or-later, as above.
