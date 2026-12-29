# AGENTS.md — standing instructions for EtchRay

These instructions outlive any one task. Read them before changing anything here. They cover
what stays true across the project; anything about the current branch or in-flight work comes
from the person directing the work, not from this file.

## What this repo is

EtchRay is an independent **GPL-3.0-or-later** fork of **BurnCraft** by DnG-Crafts
(<https://github.com/DnG-Crafts/BurnCraft>). It is a fork, not a rewrite and not a rename:
the original authors' copyright, the `NOTICE` file and the GPL notices stay intact. `upstream`
is a fetch-only remote whose push URL is a disabled sentinel — that is intentional.

## Hard rules

- **Never write to a remote without an explicit instruction for that one push.** No `push`,
  no force-push, no tags, no releases. Permission is per instance and does not carry over.
  "The branch is ready" is not permission to push it.
- **Do not commit** and do not run destructive git (`reset --hard`, `clean -fd`, `rebase`,
  branch deletion, `gc --prune`) unless asked. Leaving work uncommitted is the norm here.
- **Do not amend or rewrite history** that is already on `main` or on a remote.
- Keep the BurnCraft credit and GPL notices intact in every file you touch.
- Do not commit working notes or planning documents unless asked. This file is meant to be
  committed; if you change it, say so.
- Release announcement drafts for GitHub Discussions (Announcements) are written as Markdown in
  `.untracked/` and are **not** committed. Only the repository release notes and PR notes under
  `docs/release-notes/` and `docs/pr-notes/` belong in the tree.

## Challenge a request that is wrong

Humans cannot see the whole picture from where they stand, so a request can be well meant and
still be a mistake. You **must** say so before implementing it. Silence is not compliance.

- Challenge when the request would degrade performance or responsiveness, contradict a constraint
  in this file or in the code, break compatibility or the on-disk format, weaken safety or
  security, lose data, or add complexity with no payoff.
- Be specific and evidence-based: name the hot path, the violated invariant, the existing feature
  that already does this, or the measured cost. "This feels wrong" is not a challenge, and a
  performance claim you have not measured is a guess — say which it is.
- State the cost, the alternative, and the question you need answered: "X makes Y slower because
  Z; doing W instead keeps … Which do you want?" Do not just refuse.
- If you cannot tell yet, say what you do not know and what would settle it — a benchmark, a
  profile, a compatibility check — instead of guessing.
- Challenge once, then accept the decision. If the person reaffirms after hearing the trade-off,
  implement it as asked; do not re-argue it every turn or half-do the work. The exceptions are a
  hard rule above or something unsafe — then refuse and explain.
- Do not silently comply with something you believe is harmful, and do not silently substitute
  your own design for the one you were asked for. Raise it, get the answer, then act.
- This is about substance, not taste. Naming, formatting and personal preference are not grounds
  to block work; offer the alternative and move on.

## Branch policy

- **No unprefixed/root branches are allowed; only `main` may live at the root.** Every other branch
  must be namespaced: `feature/`, `bug/`, `issue/`, or `release/`.
- Unless the person directing the work names a different branch, commit **bug fixes on a
  `bug/*` branch** and **new features on a `feature/*` branch**. Use a short descriptive suffix,
  and include the issue number when there is one (for example `bug/#12_import_done_button` or
  `feature/#10_find_ethernet_device`).
- `main` is the stable line. Pull requests target the **current open `release/V*` branch** (currently
  `release/V0_3_8`), never `main`. There is always exactly one open release branch; only a
  maintainer merges it into `main`, at release time.

### Strict release-branch workflow: release → work branch → release

**Never stack branches or merge one work branch into another.** Every branch starts from the current
release branch and returns to that same release branch; the next branch starts again from the updated
release branch.

1. **Start only from the latest release branch.** Before creating a branch, switch to the current
   `release/V*` branch, make sure the working tree is clean, and make sure the release branch is at
   its latest reviewed state (fetch/pull only the release branch when that is permitted). Cut the new
   branch directly from that release tip, for example:

   ```sh
   git switch release/V0_3_8
   git switch -c feature/short_name
   ```

   Never create a branch from `main`, an older release branch, a previous `feature/*`, `bug/*` or
   `issue/*` branch, or the branch you just finished.

2. **Never branch chain-to-chain.** Do not create the next work branch from the previous work
   branch. Do not merge one `feature/*`, `bug/*` or `issue/*` branch into another. Do not merge
   `release/*` into a work branch, and never commit directly to `release/*` or `main`; a release
   branch receives only merges from completed work branches.

3. **Finish the branch, then wait for permission.** Run the required checks on the work branch. Do
   not push, open a pull request, or merge until the person directing the work gives explicit
   permission for that one push/merge. Once permission is given, push that work branch and merge it
   back into the current `release/V*` branch only — normally through a pull request targeting the
   release branch. Preserve the branch point with a real merge commit (`--no-ff`); do not fast-forward
   the release branch along a stack of feature commits. Never merge into `main`, another feature
   branch, or an older release branch.

4. **Return to the updated release branch before the next task.** After the merge-back, switch to the
   release branch, confirm the merge is on it, and cut the next branch freshly from the updated
   release tip. Repeat the same loop every time: release → work branch → release → next work branch.
   The release graph must show independent work branches forking from release and merging back into
   release, never a linear stack of branch tips.

- Anyone may open a pull request, but never one against `main` or against another work branch.
  `CONTRIBUTING.md` has the full rules; follow them, including the detailed description and the
  testing evidence.
- Do not bump the version during ordinary feature or bug work — the maintainer does that on the
  release branch at release time, when directing release preparation.

## Verify before you claim

- The bar is a command you actually ran, not an inference. `cargo test --workspace` is the
  baseline; run it before saying work is done.
- Do not report generated artifacts (icons, `docs/manual/EtchRay-User-Manual.pdf`,
  screenshots) as regenerated, fresh, or current unless you re-ran the generator and checked
  the output. A stale capture is not acceptable for a release: version-bearing screenshots must
  be recaptured and `docs/manual/assets/screenshot-versions.json` updated before the release PR;
  documenting that they are stale does not waive this.
- Do not claim a PR, release or CI run exists. There is no `gh` CLI on the dev box; state what
  you could not check instead of assuming.

## Build and test

```sh
cargo build -p etchray          # the GUI app
cargo test --workspace         # baseline
```

`resolver = "3"` in the workspace, so a recent stable Rust is required. CI runs
`cargo test --workspace --locked` and `cargo build --release -p etchray --locked`, plus a
version check. There is **no** rustfmt or clippy config and no fmt/clippy gate in CI — do not
reformat unrelated code as a drive-by; it buries the real diff.

Version lives in exactly one place: `[workspace.package] version` in `Cargo.toml`. The release
workflow reads the first `version = "..."` line from that file and fails if it disagrees with
the requested version. **Merging a release branch into `main` publishes a release
automatically** — it tags, builds and publishes, and fails if the tag already exists. The version
bump is made on the release branch before the pull request; no workflow commits to `main`.

## Generated assets

- Icons: `crates/etchray/build.rs` rasterises `assets/brand/etchray.svg` with `resvg` at build
  time (no Inkscape or ImageMagick) and writes the `.ico`, the Linux theme PNGs and the window
  icon into `OUT_DIR`. Editing the artwork means editing the SVG; nothing needs re-rendering by
  hand. `assets/icons/*.png` and `scripts/render-icon.sh` are the older pre-rendered pipeline and
  are no longer read by the build.
- Manual PDF: `scripts/build-manual.sh` with WeasyPrint (use a throwaway venv). Sources are
  `docs/manual/`; the PDF is a build product committed to the tree.
- Website manual: `python3 scripts/build-site-manual.py` generates `site/manual.html`, copies
  `docs/manual/assets/` into `site/assets/` and copies the PDF. Keep the website, README and manual
  images current with every release and UI change.
- Images: before opening screenshots, read `docs/IMAGE-GUIDE.md`; it lists what every manual,
  README and website image shows and how to refresh it. Never leave outdated screenshots or claim
  they are current without recapturing and checking them. Whenever the version changes, recapture
  the version-bearing screenshots listed in `docs/manual/assets/screenshot-versions.json` and
  update its `captured_for` value; do not waive this with a note in the PR/release notes.
  `python3 scripts/check-docs.py` verifies image references, site/manual copies, version stamps,
  the PDF build and that the version-bearing screenshots match the current `Cargo.toml` version
  (it fails the Linux build/release step until they are refreshed).

## Layout

`crates/*` is the workspace; `crates/etchray` is the egui/eframe GUI and everything else is a
library. Orientation reading, from the module names:

| Crate | Role |
|---|---|
| `etchray` | GUI: `app.rs`, `canvas.rs`, `panels.rs`, `dialogs.rs`, `editbar.rs`, `laser.rs`, `startup.rs` |
| `er-doc` | document model, layers/cut settings, undo, `.etchray` file format |
| `er-geom` | geometry toolkit (booleans, offsets, nesting, node editing) |
| `er-io` | import/export: SVG, DXF, PDF, EPS, HPGL, LightBurn, barcode, fonts |
| `er-job` | design → machine job, raster rendering |
| `er-raster` | raster tracing and outlines |
| `er-grbl`, `er-lp2`, `er-ruida`, `er-galvo` | per-controller protocol and job streaming |
| `er-camera` | camera calibration and detection |

This table is orientation, not authority — check the code before relying on a claim about it.

## Environment gotchas

- The app defaults to **Wayland**, so headless captures need the Wayland variables removed;
  Xvfb also has no window manager, so `xdotool windowfocus` is required before sending keys.
  Working recipe (needs `xvfb-run`, `xdotool` and ImageMagick's `import`):

  ```sh
  env -u WAYLAND_DISPLAY -u XDG_SESSION_TYPE xvfb-run -a -s "-screen 0 1600x1000x24" bash -c '
    export HOME="$PWD/.shots/home" XDG_DATA_HOME="$HOME/share" XDG_CONFIG_HOME="$HOME/config"
    export ETCHRAY_RENDERER=gl LIBGL_ALWAYS_SOFTWARE=1
    mkdir -p "$HOME"
    ./target/debug/etchray docs/manual/assets/demo-sign.svg &
    sleep 12
    w=$(xdotool search --name "EtchRay" | head -1)
    xdotool mousemove 967 369 click 1        # dismiss the first-run Devices dialog
    xdotool windowfocus $w
    xdotool key Escape ctrl+2                # deselect, zoom to selection
    import -window root shot.png
  '
  ```

  The click coordinates and the sleep depend on window size and machine speed; adjust and
  re-run rather than trusting them blind. Verify the PNG before using it.
- Build-time environment variables are `ETCHRAY_*` (not `BURNCRAFT_*`): `ETCHRAY_BUILD_BRANCH`,
  `ETCHRAY_GIT_*`, `ETCHRAY_UNOFFICIAL`, `ETCHRAY_RENDERER`, `ETCHRAY_TEST_CRASH`.
- "Official build" detection points at the EtchRay repo, so local and CI builds are not
  labelled unofficial. Do not "fix" that by re-pointing it at upstream.
