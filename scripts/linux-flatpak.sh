#!/bin/sh
# Builds a single-file Flatpak bundle from the current source tree.
#
#   sh scripts/linux-flatpak.sh
#
# Needs flatpak and flatpak-builder (the org.flatpak.Builder app works too), plus the
# Freedesktop runtime, SDK and extensions named in packaging/flatpak/com.etchray.EtchRay.yml.
# The Rust crates are vendored through packaging/flatpak/cargo-sources.json; regenerate it
# with flatpak-cargo-generator.py from Cargo.lock when dependencies change:
#   python3 flatpak-cargo-generator.py Cargo.lock -o packaging/flatpak/cargo-sources.json
# The result is dist/EtchRay-<version>-linux-x86_64.flatpak.
set -eu

cd "$(dirname "$0")/.."
ROOT=$(pwd -P)
VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n 1)
NAME="EtchRay-$VERSION-linux-x86_64"
MANIFEST="$ROOT/packaging/flatpak/com.etchray.EtchRay.yml"
BUILD="$ROOT/dist/flatpak-build"
REPO="$ROOT/dist/flatpak-repo"
OUT="$ROOT/dist/$NAME.flatpak"
CACHE="${XDG_CACHE_HOME:-$HOME/.cache}/etchray/flatpak-builder"

die() {
    echo "error: $*" >&2
    exit 1
}

[ -n "$VERSION" ] || die "could not read the version from Cargo.toml."
[ -f "$MANIFEST" ] || die "missing Flatpak manifest: $MANIFEST"
[ -f "$ROOT/packaging/flatpak/cargo-sources.json" ] || die "missing packaging/flatpak/cargo-sources.json (generate it with flatpak-cargo-generator.py)."
command -v flatpak >/dev/null 2>&1 || die "flatpak is not installed."

if command -v flatpak-builder >/dev/null 2>&1; then
    builder() { flatpak-builder "$@"; }
elif flatpak info org.flatpak.Builder >/dev/null 2>&1; then
    builder() { flatpak run org.flatpak.Builder "$@"; }
else
    die "flatpak-builder is not installed; install it or the org.flatpak.Builder Flatpak app."
fi

rm -rf "$BUILD" "$REPO" "$OUT"
mkdir -p "$ROOT/dist" "$CACHE"

if ! builder --force-clean --disable-rofiles-fuse --state-dir="$CACHE" --repo="$REPO" "$BUILD" "$MANIFEST"; then
    die "flatpak-builder could not build the Flatpak."
fi
if ! flatpak build-bundle --arch=x86_64 \
    --runtime-repo=https://flathub.org/repo/flathub.flatpakrepo \
    "$REPO" "$OUT" com.etchray.EtchRay; then
    rm -f "$OUT"
    die "flatpak build-bundle could not create $OUT."
fi
rm -rf "$BUILD" "$REPO"
[ -f "$OUT" ] || die "the Flatpak bundle was not produced."

echo "Built $OUT ($(du -h "$OUT" | cut -f1))"
if command -v sha256sum >/dev/null 2>&1; then
    echo "SHA-256: $(sha256sum "$OUT" | cut -d' ' -f1)"
elif command -v shasum >/dev/null 2>&1; then
    echo "SHA-256: $(shasum -a 256 "$OUT" | cut -d' ' -f1)"
fi
