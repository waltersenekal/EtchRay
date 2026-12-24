#!/usr/bin/env python3
"""Check that the manual, README, website and image assets are in sync for this version.

Run after rebuilding the manual/website or changing screenshots:
    python3 scripts/check-docs.py

It checks:
- every local image referenced by README.md, docs/manual/manual.html and site/index.html exists;
- docs/manual/assets and assets/screenshots are copied byte-for-byte into site/assets;
- site/icon.png matches the 512 px icon;
- the site manual copy of the PDF matches docs/manual/EtchRay-User-Manual.pdf;
- the website manual and PDF carry the current version from Cargo.toml;
- each image is listed in docs/IMAGE-GUIDE.md, and key docs use the current release branch;
- the version-bearing screenshots recorded in docs/manual/assets/screenshot-versions.json were
  captured for the current Cargo.toml version (recapture them when bumping the version).
"""

from __future__ import annotations

import hashlib
import html
import json
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
ERRORS: list[str] = []


def fail(message: str) -> None:
    ERRORS.append(message)


def version() -> str:
    text = (ROOT / "Cargo.toml").read_text(encoding="utf-8")
    match = re.search(r'(?m)^version = "([^"]+)"', text)
    if not match:
        fail("Cargo.toml: no workspace version found")
        return ""
    return match.group(1)


def digest(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


def references(path: Path) -> list[str]:
    text = path.read_text(encoding="utf-8")
    refs = re.findall(r"""<img[^>]+src=["']([^"']+)["']""", text, re.I)
    refs += re.findall(r"""!\[[^\]]*\]\(([^)\s]+)""", text)
    out: list[str] = []
    for ref in refs:
        ref = html.unescape(ref).strip()
        if not ref or ref.startswith(("http://", "https://", "data:", "#", "mailto:")):
            continue
        out.append(ref)
    return out


def check_references(path: Path) -> None:
    for ref in references(path):
        if ref.startswith("{{"):
            continue
        target = (path.parent / ref).resolve()
        if not target.is_file():
            fail(f"{path.relative_to(ROOT)}: missing image reference {ref}")


def check_site_assets() -> None:
    manual_assets = ROOT / "docs" / "manual" / "assets"
    site_assets = ROOT / "site" / "assets"
    for item in sorted(manual_assets.iterdir()):
        if not item.is_file():
            continue
        copied = site_assets / item.name
        if not copied.is_file():
            fail(f"site/assets: missing {item.name} (run scripts/build-site-manual.py)")
        elif digest(item) != digest(copied):
            fail(f"site/assets/{item.name}: differs from docs/manual/assets/{item.name} (run scripts/build-site-manual.py)")
    for item in sorted(site_assets.iterdir()):
        if item.is_file() and not (manual_assets / item.name).is_file():
            fail(f"site/assets/{item.name}: extra file not in docs/manual/assets")

    pdf = ROOT / "docs" / "manual" / "EtchRay-User-Manual.pdf"
    site_pdf = ROOT / "site" / "EtchRay-User-Manual.pdf"
    if not pdf.is_file():
        fail("docs/manual/EtchRay-User-Manual.pdf is missing")
    elif not pdf.read_bytes().startswith(b"%PDF"):
        fail("docs/manual/EtchRay-User-Manual.pdf is not a PDF")
    elif not site_pdf.is_file() or digest(pdf) != digest(site_pdf):
        fail("site/EtchRay-User-Manual.pdf differs from docs/manual/EtchRay-User-Manual.pdf (run scripts/build-site-manual.py)")

    site_icon = ROOT / "site" / "icon.png"
    icon512 = ROOT / "assets" / "icons" / "icon-512.png"
    if not site_icon.is_file() or digest(site_icon) != digest(icon512):
        fail("site/icon.png does not match assets/icons/icon-512.png")



def check_versions(current: str) -> None:
    site_manual = ROOT / "site" / "manual.html"
    if not site_manual.is_file():
        fail("site/manual.html is missing")
    else:
        text = site_manual.read_text(encoding="utf-8")
        if f"EtchRay {current}" not in text:
            fail(f"site/manual.html does not contain EtchRay {current} (run scripts/build-site-manual.py)")
        for old in re.findall(r"EtchRay (\d+\.\d+\.\d+)", text):
            if old != current:
                fail(f"site/manual.html contains stale version EtchRay {old}")
    expected_branch = "release/V" + current.replace(".", "_")
    for relative in (
        "README.md",
        "CONTRIBUTING.md",
        "docs/manual/manual.html",
        "site/index.html",
        "docs/RELEASING.md",
        "docs/farm-getting-started.md",
        ".github/pull_request_template.md",
    ):
        text = (ROOT / relative).read_text(encoding="utf-8")
        for old_branch in set(re.findall(r"release/V\d+_\d+_\d+", text)):
            if old_branch != expected_branch:
                fail(f"{relative}: contains stale release branch name {old_branch} (expected {expected_branch})")


def check_screenshot_versions(current: str) -> None:
    manifest_path = ROOT / "docs" / "manual" / "assets" / "screenshot-versions.json"
    if not manifest_path.is_file():
        fail("docs/manual/assets/screenshot-versions.json is missing (record the version-bearing screenshots)")
        return
    try:
        manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
    except (OSError, json.JSONDecodeError) as error:
        fail(f"docs/manual/assets/screenshot-versions.json: {error}")
        return
    captured = manifest.get("captured_for")
    if not isinstance(captured, str) or not captured:
        fail("docs/manual/assets/screenshot-versions.json: missing captured_for version")
    elif captured != current:
        fail(
            f"version-bearing screenshots were captured for EtchRay {captured}, "
            f"but Cargo.toml is {current}; recapture them per docs/IMAGE-GUIDE.md and update "
            "docs/manual/assets/screenshot-versions.json (do not waive this in a PR note)"
        )
    images = manifest.get("version_bearing_images")
    if not isinstance(images, list) or not all(isinstance(item, str) for item in images):
        fail("docs/manual/assets/screenshot-versions.json: version_bearing_images must be a list of paths")
        return
    required = {
        "assets/screenshots/main-window.png",
        "assets/screenshots/rotary-workspace.png",
        "docs/manual/assets/about-dialog.png",
        "docs/manual/assets/rotary-workspace.png",
        "docs/manual/assets/workspace-annotated.png",
    }
    missing = required - set(images)
    if missing:
        fail(
            "docs/manual/assets/screenshot-versions.json is missing version-bearing images: "
            + ", ".join(sorted(missing))
        )
    for relative in images:
        if not (ROOT / relative).is_file():
            fail(f"docs/manual/assets/screenshot-versions.json references missing image {relative}")


def check_image_guide() -> None:
    guide = ROOT / "docs" / "IMAGE-GUIDE.md"
    if not guide.is_file():
        fail("docs/IMAGE-GUIDE.md is missing")
        return
    text = guide.read_text(encoding="utf-8")
    for folder in (ROOT / "docs" / "manual" / "assets", ROOT / "assets" / "screenshots"):
        for item in sorted(folder.iterdir()):
            if item.is_file() and item.name not in text:
                fail(f"docs/IMAGE-GUIDE.md: does not describe {item.relative_to(ROOT)}")


def main() -> int:
    current = version()
    for relative in ("README.md", "docs/manual/manual.html", "site/index.html", "site/manual.html"):
        path = ROOT / relative
        if not path.is_file():
            fail(f"{relative}: missing")
        else:
            check_references(path)
    check_site_assets()
    check_versions(current)
    check_screenshot_versions(current)
    check_image_guide()
    if ERRORS:
        for error in ERRORS:
            print(f"ERROR: {error}", file=sys.stderr)
        return 1
    print(f"docs OK: EtchRay {current}, images and website copies in sync")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
