# EtchRay user manual

The distributable manual is **`EtchRay-User-Manual.pdf`**.

- `manual.html` and `manual.css` are the source.
- `assets/` contains the app screenshots and the demonstration sign used in them.
- `EtchRay-User-Manual.pdf` is the generated A4 PDF that ships with the Windows zip and the
  macOS app bundle.

## Rebuilding the PDF

The manual is rendered with [WeasyPrint](https://weasyprint.org/). It is a Python package with
Pango as a system dependency. Install it once, then run the build script:

```bash
python3 -m pip install weasyprint
sh scripts/build-manual.sh
```

To use an existing virtual environment or a different executable:

```bash
WEASYPRINT=/path/to/venv/bin/weasyprint sh scripts/build-manual.sh
```

The script writes `docs/manual/EtchRay-User-Manual.pdf` and leaves the HTML source unchanged.
The checked-in PDF is the copy to distribute; the build script is only needed when the text or
screenshots change.

## Screenshots

The screenshots are from the real EtchRay app, not mocked up. They show EtchRay 0.3.6 with a GRBL
machine (Falcon A1) and `assets/demo-sign.svg`. `docs/IMAGE-GUIDE.md` is the complete index of
what each screenshot and image contains, where it is used and how to recapture it — read it before
rechecking images. If you change a dialog or the UI/version, update the matching image in `assets/`
(and its README copy in `assets/screenshots/` if used there), update the figure in `manual.html`,
then rebuild the PDF and website manual and run `python3 scripts/check-docs.py`.

The current set covers the annotated workspace, main window, tabbed Settings (General tab with
origin, fonts and updates), Devices, Find My Laser on the network, Art panel, Cut Settings, Test
patterns, Preview, Rotary workspace/preview and About.

## Website

`site/index.html` is the public home page and `site/manual.html` is the navigable online manual.
Rebuild the online manual (including copying the images and PDF into `site/`) with:

```bash
python3 scripts/build-site-manual.py
```

It extracts the chapters from `manual.html`, adds section anchors and a sidebar table of contents,
and replaces `{{VERSION}}` from `Cargo.toml`.

## Versioning

The manual uses `{{VERSION}}` in its HTML and CSS. `scripts/build-manual.sh` fills it from the
workspace version in `Cargo.toml`, so the cover and page header follow the current release. The
exact build branch and commit are shown by **Help → About** in the app.
