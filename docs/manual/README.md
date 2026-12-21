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

The screenshots are from the real EtchRay app, not mocked up. `workspace-annotated.png`,
`preview.png`, `rotary-workspace.png`, `rotary-preview.png` and `settings-origin-fonts.png`
use a GRBL machine and the demonstration sign. The rotary screenshots use the Rotary work area
and cylinder preview; the settings screenshot shows the origin and embedded-font options. If you
change a dialog significantly, update the matching image in `assets/` and the figure in
`manual.html`.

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
exact build branch and commit are shown by **Help → About EtchRay** in the app.
