#!/usr/bin/env python3
"""Build the EtchRay Windows installer from a packaged Windows zip.

Examples:
    python3 scripts/windows-installer.py --version 0.4.0 \
        --zip dist/EtchRay-0.4.0-windows-x86_64.zip

The installer is compiled with Inno Setup (ISCC.exe) and written beside the zip as
dist/EtchRay-<version>-windows-x86_64-setup.exe. On Windows ISCC.exe is found on PATH or in the
usual Inno Setup 6/7 install folders; set ISCC to override it. On Linux/macOS, if ISCC points at an
.exe and Wine is installed, it is run through Wine for local checks.
"""

from __future__ import annotations

import argparse
import os
import shutil
import struct
import subprocess
import sys
import tempfile
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SCRIPT = ROOT / "scripts" / "windows-installer.iss"
ICON_SIZES = (16, 20, 24, 32, 40, 48, 64, 128, 256)


def fail(message: str) -> None:
    print(f"error: {message}", file=sys.stderr)
    raise SystemExit(1)


def write_ico(destination: Path) -> None:
    """Build a multi-size ICO containing the PNG icon frames (Vista+ PNG-compressed ICO)."""
    frames: list[tuple[int, bytes]] = []
    for size in ICON_SIZES:
        source = ROOT / "assets" / "icons" / f"icon-{size}.png"
        if not source.is_file():
            fail(f"missing icon: {source}")
        frames.append((size, source.read_bytes()))
    header = struct.pack("<HHH", 0, 1, len(frames))
    offset = 6 + 16 * len(frames)
    entries = bytearray()
    blob = bytearray()
    for size, data in frames:
        width = 0 if size >= 256 else size
        height = 0 if size >= 256 else size
        entries += struct.pack("<BBBBHHII", width, height, 0, 0, 1, 32, len(data), offset)
        blob += data
        offset += len(data)
    destination.write_bytes(header + bytes(entries) + bytes(blob))


def find_iscc(explicit: str | None) -> list[str]:
    candidates: list[str] = []
    for value in (explicit, os.environ.get("ISCC")):
        if value:
            candidates.append(value)
    for name in ("ISCC.exe", "iscc.exe", "ISCC", "iscc"):
        found = shutil.which(name)
        if found:
            candidates.append(found)
    if os.name == "nt":
        roots = [
            os.environ.get("ProgramFiles(x86)", r"C:\Program Files (x86)"),
            os.environ.get("ProgramFiles", r"C:\Program Files"),
            os.environ.get("LOCALAPPDATA", r"C:\Users\Public") + r"\Programs",
        ]
        for root in roots:
            for version in ("Inno Setup 7", "Inno Setup 6", "Inno Setup 5"):
                candidates.append(os.path.join(root, version, "ISCC.exe"))
    iscc = next((Path(c) for c in candidates if Path(c).is_file()), None)
    if iscc is None:
        fail(
            "Inno Setup compiler (ISCC.exe) was not found; install Inno Setup 6 or newer "
            "or set ISCC to the path of ISCC.exe."
        )
    if os.name != "nt" and iscc.suffix.lower() == ".exe":
        wine = shutil.which("wine")
        if not wine:
            fail(f"found {iscc}, but running it needs Wine on this platform (or build on Windows).")
        return [wine, str(iscc)]
    return [str(iscc)]


def inno_path(path: Path, via_wine: bool) -> str:
    if not via_wine:
        return str(path.resolve())
    winepath = shutil.which("winepath")
    if not winepath:
        fail("running ISCC through Wine also needs winepath.")
    return subprocess.check_output([winepath, "-w", str(path.resolve())], text=True).strip()


def find_stage(extracted: Path) -> Path:
    matches = [path.parent for path in extracted.rglob("etchray.exe")]
    if not matches:
        fail("the Windows zip has no etchray.exe to install.")
    if len(matches) > 1:
        fail("the Windows zip contains more than one etchray.exe.")
    return matches[0]


def main() -> None:
    parser = argparse.ArgumentParser(description="Build the EtchRay Windows installer with Inno Setup.")
    parser.add_argument("--version", required=True, help="EtchRay version, e.g. 0.4.0")
    parser.add_argument("--zip", required=True, help="Windows release zip to wrap in the installer")
    parser.add_argument("--output-dir", default="dist", help="where to write the setup executable")
    parser.add_argument("--iscc", help="path to ISCC.exe (defaults to PATH or the usual install folders)")
    args = parser.parse_args()

    zip_path = Path(args.zip).resolve()
    if not zip_path.is_file():
        fail(f"Windows zip not found: {zip_path}")
    if not SCRIPT.is_file():
        fail(f"Inno Setup script not found: {SCRIPT}")

    output_dir = Path(args.output_dir)
    if not output_dir.is_absolute():
        output_dir = (ROOT / output_dir).resolve()
    else:
        output_dir = output_dir.resolve()
    output_dir.mkdir(parents=True, exist_ok=True)
    base = f"EtchRay-{args.version}-windows-x86_64-setup"
    output = output_dir / f"{base}.exe"
    if output.exists():
        output.unlink()

    iscc = find_iscc(args.iscc)
    via_wine = len(iscc) > 1
    with tempfile.TemporaryDirectory(prefix="etchray-installer-") as temp_name:
        temp = Path(temp_name)
        extracted = temp / "zip"
        with zipfile.ZipFile(zip_path) as bundle:
            bundle.extractall(extracted)
        stage = find_stage(extracted)
        icon = temp / "etchray.ico"
        write_ico(icon)
        args_list = [
            *iscc,
            "/Q",
            f"/DAppVersion={args.version}",
            f"/DStageDir={inno_path(stage, via_wine)}",
            f"/DOutputDir={inno_path(output_dir, via_wine)}",
            f"/DOutputBaseFilename={base}",
            f"/DSetupIcon={inno_path(icon, via_wine)}",
            f"/DWizardImage={inno_path(ROOT / 'assets' / 'windows' / 'installer-welcome.bmp', via_wine)}",
            f"/DWizardSmallImage={inno_path(ROOT / 'assets' / 'windows' / 'installer-small.bmp', via_wine)}",
            inno_path(SCRIPT, via_wine),
        ]
        result = subprocess.run(args_list, text=True)
        if result.returncode != 0:
            fail(f"Inno Setup failed with exit code {result.returncode}.")

    if not output.is_file():
        fail(f"Inno Setup finished but {output} was not produced.")
    print(output)


if __name__ == "__main__":
    main()
