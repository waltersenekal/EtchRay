#!/bin/sh
# Builds an AppImage from a release build of EtchRay.
#
#   cargo build --release -p etchray
#   sh scripts/linux-appimage.sh [path/to/etchray]
#
# Uses appimagetool, downloaded once into the user cache (or set APPIMAGETOOL to an existing
# binary). The result is dist/EtchRay-<version>-linux-x86_64.AppImage.
set -eu

cd "$(dirname "$0")/.."
ROOT=$(pwd -P)
VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n 1)
BIN=${1:-$ROOT/target/release/etchray}
NAME="EtchRay-$VERSION-linux-x86_64"
APPDIR="$ROOT/dist/$NAME.AppDir"
OUT="$ROOT/dist/$NAME.AppImage"
CACHE="${XDG_CACHE_HOME:-$HOME/.cache}/etchray"
TOOL_URL="https://github.com/AppImage/appimagetool/releases/download/continuous/appimagetool-x86_64.AppImage"

die() {
    echo "error: $*" >&2
    exit 1
}

[ -n "$VERSION" ] || die "could not read the version from Cargo.toml."
[ -x "$BIN" ] || die "$BIN does not exist; build it first with: cargo build --release -p etchray"

if [ -n "${APPIMAGETOOL:-}" ]; then
    TOOL=$APPIMAGETOOL
else
    TOOL="$CACHE/appimagetool-x86_64.AppImage"
    if [ ! -x "$TOOL" ]; then
        command -v curl >/dev/null 2>&1 || die "curl is needed to download appimagetool; install curl or set APPIMAGETOOL."
        mkdir -p "$CACHE"
        echo "Downloading appimagetool..."
        curl -fsSL "$TOOL_URL" -o "$TOOL" || die "could not download appimagetool from $TOOL_URL"
        chmod 755 "$TOOL"
    fi
fi

clean_up() {
    rm -rf "$APPDIR"
}
trap clean_up EXIT
trap 'exit 1' HUP INT TERM

SRC_REPO=
SRC_BRANCH=
COMMIT=
MARK=
if command -v git >/dev/null 2>&1 && git rev-parse --git-dir >/dev/null 2>&1; then
    SRC_REPO=$(git remote get-url origin 2>/dev/null || true)
    SRC_BRANCH=$(git symbolic-ref --short -q HEAD 2>/dev/null || true)
    COMMIT=$(git rev-parse --short=12 HEAD 2>/dev/null || true)
    if [ -n "$(git status --porcelain --untracked-files=no 2>/dev/null)" ]; then
        MARK=-dirty
    fi
fi

rm -rf "$APPDIR" "$OUT"
mkdir -p "$APPDIR/usr/bin" "$APPDIR/usr/share/applications" \
    "$APPDIR/usr/share/doc/etchray" "$APPDIR/usr/share/metainfo"

install -m 755 "$BIN" "$APPDIR/usr/bin/etchray"
for size in 16 24 32 48 64 128 256; do
    src="$ROOT/assets/icons/icon-$size.png"
    [ -f "$src" ] || die "missing icon: $src"
    dir="$APPDIR/usr/share/icons/hicolor/${size}x${size}/apps"
    mkdir -p "$dir"
    install -m 644 "$src" "$dir/org.etchray.EtchRay.png"
done
# AppImage tools expect the desktop file and icon at the AppDir root.
install -m 644 "$ROOT/assets/icons/icon-256.png" "$APPDIR/org.etchray.EtchRay.png"
install -m 644 "$ROOT/assets/icons/icon-256.png" "$APPDIR/etchray.png"

cat > "$APPDIR/org.etchray.EtchRay.desktop" <<'EOF'
[Desktop Entry]
Type=Application
Version=1.0
Name=EtchRay
GenericName=Laser cutter software
Comment=Design, prepare and run jobs on laser cutters and engravers
Exec=etchray %f
Icon=org.etchray.EtchRay
Terminal=false
Categories=Graphics;Engineering;
Keywords=laser;lasercut;engrave;cut;svg;dxf;
StartupNotify=true
StartupWMClass=org.etchray.EtchRay
EOF
cp "$APPDIR/org.etchray.EtchRay.desktop" "$APPDIR/usr/share/applications/"

cat > "$APPDIR/usr/share/metainfo/org.etchray.EtchRay.metainfo.xml" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<component type="desktop-application">
  <id>org.etchray.EtchRay</id>
  <name>EtchRay</name>
  <summary>Design, prepare and run jobs on laser cutters and engravers</summary>
  <project_license>GPL-3.0-or-later</project_license>
  <url type="homepage">https://etchray.com/</url>
  <url type="bugtracker">https://github.com/waltersenekal/EtchRay/issues</url>
  <url type="help">https://etchray.com/manual.html</url>
  <launchable type="desktop-id">org.etchray.EtchRay.desktop</launchable>
  <description>
    <p>EtchRay is a free desktop application for laser cutters and engravers. Draw or import a design, assign cut, fill and image settings by layer, preview the toolpath, then frame and run the job.</p>
  </description>
  <releases>
    <release version="$VERSION" date="$(date -u +%Y-%m-%d)"/>
  </releases>
</component>
EOF

cp "$ROOT/README.md" "$ROOT/CHANGELOG.md" "$ROOT/LICENSE" "$ROOT/NOTICE" "$ROOT/docs/manual/EtchRay-User-Manual.pdf" "$APPDIR/usr/share/doc/etchray/"
{
    echo "EtchRay $VERSION"
    echo
    echo "Built:   $(date -u '+%Y-%m-%d %H:%M UTC')"
    echo "Target:  Linux x86_64 (AppImage)"
    if [ -n "$SRC_REPO" ]; then
        echo "Source:  $SRC_REPO${SRC_BRANCH:+ (branch $SRC_BRANCH)}"
    fi
    if [ -n "$COMMIT" ]; then
        echo "Commit:  $COMMIT$MARK"
    fi
    echo "Rust:    $(rustc --version 2>/dev/null || echo unknown)"
} > "$APPDIR/usr/share/doc/etchray/BUILD-INFO.txt"

cat > "$APPDIR/AppRun" <<'EOF'
#!/bin/sh
HERE="$(dirname "$(readlink -f "$0")")"
# A running AppImage lives in a temporary read-only mount; do not write a menu entry pointing at it.
export ETCHRAY_NO_DESKTOP_INSTALL=1
exec "$HERE/usr/bin/etchray" "$@"
EOF
chmod 755 "$APPDIR/AppRun"

# appimagetool needs mksquashfs from squashfs-tools.
command -v mksquashfs >/dev/null 2>&1 || die "mksquashfs is not installed; install squashfs-tools."

echo "Building $NAME.AppImage..."
if ! ARCH=x86_64 APPIMAGE_EXTRACT_AND_RUN=1 "$TOOL" --no-appstream "$APPDIR" "$OUT"; then
    rm -f "$OUT"
    die "appimagetool could not build the AppImage."
fi
[ -f "$OUT" ] || die "the AppImage was not produced."
chmod 755 "$OUT"
echo "Built $OUT ($(du -h "$OUT" | cut -f1))"
if command -v sha256sum >/dev/null 2>&1; then
    echo "SHA-256: $(sha256sum "$OUT" | cut -d' ' -f1)"
fi
