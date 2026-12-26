#!/bin/sh
# Builds a Debian/Ubuntu .deb package from a release build of EtchRay.
#
#   cargo build --release -p etchray
#   sh scripts/linux-deb.sh [path/to/etchray]
#
# The package installs /usr/bin/etchray, the desktop entry, themed icons and documentation.
# The result is dist/EtchRay-<version>-linux-x86_64.deb.
set -eu

cd "$(dirname "$0")/.."
ROOT=$(pwd -P)
VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n 1)
BIN=${1:-$ROOT/target/release/etchray}
NAME="EtchRay-$VERSION-linux-x86_64"
STAGE="$ROOT/dist/$NAME"
DEB="$ROOT/dist/$NAME.deb"

die() {
    echo "error: $*" >&2
    exit 1
}

[ -n "$VERSION" ] || die "could not read the version from Cargo.toml."
[ -x "$BIN" ] || die "$BIN does not exist; build it first with: cargo build --release -p etchray"
command -v dpkg-deb >/dev/null 2>&1 || die "dpkg-deb is not installed; install dpkg-dev."

clean_up() {
    rm -rf "$STAGE"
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

mkdir -p "$STAGE/DEBIAN" "$STAGE/usr/bin" "$STAGE/usr/share/applications" \
    "$STAGE/usr/share/doc/etchray" "$STAGE/usr/share/metainfo"
rm -rf "$DEB"

install -m 755 "$BIN" "$STAGE/usr/bin/etchray"
for size in 16 24 32 48 64 128 256; do
    src="$ROOT/assets/icons/icon-$size.png"
    [ -f "$src" ] || die "missing icon: $src"
    dir="$STAGE/usr/share/icons/hicolor/${size}x${size}/apps"
    mkdir -p "$dir"
    install -m 644 "$src" "$dir/org.etchray.EtchRay.png"
done

cat > "$STAGE/usr/share/applications/org.etchray.EtchRay.desktop" <<'EOF'
[Desktop Entry]
Type=Application
Version=1.0
Name=EtchRay
GenericName=Laser cutter software
Comment=Design, prepare and run jobs on laser cutters and engravers
Exec=/usr/bin/etchray %f
Icon=org.etchray.EtchRay
Terminal=false
Categories=Graphics;Engineering;
Keywords=laser;lasercut;engrave;cut;svg;dxf;
StartupNotify=true
StartupWMClass=org.etchray.EtchRay
EOF

cat > "$STAGE/usr/share/metainfo/org.etchray.EtchRay.metainfo.xml" <<EOF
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

cp "$ROOT/README.md" "$ROOT/CHANGELOG.md" "$ROOT/LICENSE" "$ROOT/NOTICE" "$ROOT/docs/manual/EtchRay-User-Manual.pdf" "$STAGE/usr/share/doc/etchray/"
[ -f "$ROOT/docs/manual/EtchRay-User-Manual.pdf" ] || die "missing docs/manual/EtchRay-User-Manual.pdf"

cat > "$STAGE/usr/share/doc/etchray/copyright" <<EOF
Format: https://www.debian.org/doc/packaging-manuals/copyright-format/1.0/
Upstream-Name: EtchRay
Upstream-Contact: EtchRay contributors
Source: https://github.com/waltersenekal/EtchRay
License: GPL-3.0-or-later
 EtchRay is free software: you can redistribute it and/or modify it under
 the terms of the GNU General Public License as published by the Free
 Software Foundation, either version 3 of the License, or (at your option)
 any later version.
 .
 On Debian systems, the complete text of the GNU General Public License
 version 3 can be found in /usr/share/common-licenses/GPL-3.
 .
 EtchRay began as a fork of BurnCraft by DnG-Crafts and contributors; see
 NOTICE for the original copyright and notices.
EOF

{
    echo "EtchRay $VERSION"
    echo
    echo "Built:   $(date -u '+%Y-%m-%d %H:%M UTC')"
    echo "Target:  Linux x86_64 (Debian package)"
    if [ -n "$SRC_REPO" ]; then
        echo "Source:  $SRC_REPO${SRC_BRANCH:+ (branch $SRC_BRANCH)}"
    fi
    if [ -n "$COMMIT" ]; then
        echo "Commit:  $COMMIT$MARK"
    fi
    echo "Rust:    $(rustc --version 2>/dev/null || echo unknown)"
    echo
    echo "Original project: https://github.com/DnG-Crafts/BurnCraft"
} > "$STAGE/usr/share/doc/etchray/BUILD-INFO.txt"

cat > "$STAGE/DEBIAN/postinst" <<'EOF'
#!/bin/sh
set -e
if command -v update-desktop-database >/dev/null 2>&1; then
    update-desktop-database -q /usr/share/applications || true
fi
if command -v gtk-update-icon-cache >/dev/null 2>&1; then
    gtk-update-icon-cache -q -t /usr/share/icons/hicolor || true
fi

# Put a launcher on the installing user's desktop too, using their XDG desktop folder.
install_desktop_shortcut() {
    user=""
    if [ -n "${PKEXEC_UID:-}" ]; then
        user=$(id -nu "$PKEXEC_UID" 2>/dev/null || true)
    fi
    if [ -z "$user" ] && [ -n "${SUDO_USER:-}" ]; then
        user="$SUDO_USER"
    fi
    if [ -z "$user" ] && [ -n "${DOAS_USER:-}" ]; then
        user="$DOAS_USER"
    fi
    if [ -z "$user" ] || [ "$user" = "root" ]; then
        return 0
    fi
    home=$(getent passwd "$user" | cut -d: -f6)
    if [ -z "$home" ] || [ ! -d "$home" ]; then
        return 0
    fi
    desktop=""
    if [ -f "$home/.config/user-dirs.dirs" ]; then
        desktop=$(sed -n 's/^XDG_DESKTOP_DIR="\(.*\)"$/\1/p' "$home/.config/user-dirs.dirs" | head -n 1)
        desktop=$(printf '%s' "$desktop" | sed "s|\$HOME|$home|g")
        case "$desktop" in
            /*) ;;
            *) desktop="" ;;
        esac
    fi
    if [ -z "$desktop" ]; then
        desktop="$home/Desktop"
    fi
    if [ ! -d "$desktop" ]; then
        return 0
    fi
    dest="$desktop/EtchRay.desktop"
    cp /usr/share/applications/org.etchray.EtchRay.desktop "$dest"
    group=$(id -gn "$user" 2>/dev/null || true)
    if [ -n "$group" ]; then
        chown "$user:$group" "$dest" 2>/dev/null || true
    fi
    chmod 755 "$dest" 2>/dev/null || true
    if command -v gio >/dev/null 2>&1 && command -v runuser >/dev/null 2>&1; then
        runuser -u "$user" -- gio set "$dest" metadata::trusted true >/dev/null 2>&1 || true
    fi
}
# Only create the desktop shortcut on a fresh install, not on upgrades: if the user removed it,
# an update must not silently put it back.
if [ -z "${2:-}" ]; then
    install_desktop_shortcut || true
fi
exit 0
EOF
cat > "$STAGE/DEBIAN/postrm" <<'EOF'
#!/bin/sh
set -e
if command -v update-desktop-database >/dev/null 2>&1; then
    update-desktop-database -q /usr/share/applications || true
fi
if command -v gtk-update-icon-cache >/dev/null 2>&1; then
    gtk-update-icon-cache -q -t /usr/share/icons/hicolor || true
fi

remove_desktop_shortcut() {
    user=""
    if [ -n "${PKEXEC_UID:-}" ]; then
        user=$(id -nu "$PKEXEC_UID" 2>/dev/null || true)
    fi
    if [ -z "$user" ] && [ -n "${SUDO_USER:-}" ]; then
        user="$SUDO_USER"
    fi
    if [ -z "$user" ] && [ -n "${DOAS_USER:-}" ]; then
        user="$DOAS_USER"
    fi
    if [ -z "$user" ] || [ "$user" = "root" ]; then
        return 0
    fi
    home=$(getent passwd "$user" | cut -d: -f6)
    if [ -z "$home" ] || [ ! -d "$home" ]; then
        return 0
    fi
    desktop=""
    if [ -f "$home/.config/user-dirs.dirs" ]; then
        desktop=$(sed -n 's/^XDG_DESKTOP_DIR="\(.*\)"$/\1/p' "$home/.config/user-dirs.dirs" | head -n 1)
        desktop=$(printf '%s' "$desktop" | sed "s|\$HOME|$home|g")
        case "$desktop" in
            /*) ;;
            *) desktop="" ;;
        esac
    fi
    if [ -z "$desktop" ]; then
        desktop="$home/Desktop"
    fi
    rm -f "$desktop/EtchRay.desktop"
}
case "${1:-}" in
    remove|purge)
        remove_desktop_shortcut || true
        ;;
esac
exit 0
EOF
chmod 755 "$STAGE/DEBIAN/postinst" "$STAGE/DEBIAN/postrm"

SIZE=$(du -sk "$STAGE/usr" | awk '{print $1}')
cat > "$STAGE/DEBIAN/control" <<EOF
Package: etchray
Version: $VERSION
Section: graphics
Priority: optional
Architecture: amd64
Maintainer: EtchRay contributors
Installed-Size: $SIZE
Depends: libc6, libgcc-s1, libudev1, libx11-6, libxkbcommon0, libwayland-client0, libgl1 | libegl1
Recommends: libnss3
Description: Laser cutter and engraver design and control software
 EtchRay is a desktop application for laser cutters and engravers. It covers
 drawing, importing, layer-based cut settings, toolpath preview, rotary
 setups and machine control for Ruida, GRBL/G-code, galvo and LaserPecker 2
 controllers. It is free software under the GPL-3.0-or-later.
EOF

dpkg-deb --root-owner-group --build "$STAGE" "$DEB" >/dev/null
echo "Built $DEB ($(du -h "$DEB" | cut -f1))"
if command -v sha256sum >/dev/null 2>&1; then
    echo "SHA-256: $(sha256sum "$DEB" | cut -d' ' -f1)"
fi
