#!/bin/sh
# Packages the EtchRay Farm server and its built web console for Linux.
#
#   cargo build --release -p etchrayd
#   (cd web && npm ci && npm run build)
#   sh scripts/linux-farm.sh [path/to/etchrayd] [path/to/web/dist]
#
# The result is dist/EtchRayFarm-<version>-linux-x86_64.tar.gz.
set -eu

cd "$(dirname "$0")/.."
ROOT=$(pwd -P)
VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n 1)
NAME="EtchRayFarm-$VERSION-linux-x86_64"
BIN=${1:-$ROOT/target/release/etchrayd}
WEB=${2:-$ROOT/web/dist}
STAGE="$ROOT/dist/$NAME"
TAR="$ROOT/dist/$NAME.tar.gz"

die() {
    echo "error: $*" >&2
    exit 1
}

[ -n "$VERSION" ] || die "could not read the version from Cargo.toml."
[ -f "$BIN" ] || die "$BIN does not exist; build it first with: cargo build --release -p etchrayd"
[ -f "$WEB/index.html" ] || die "$WEB/index.html does not exist; build the console first with: cd web && npm ci && npm run build"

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

rm -rf "$STAGE" "$TAR"
mkdir -p "$STAGE/web" "$STAGE/docs"
install -m 755 "$BIN" "$STAGE/etchrayd"
cp -R "$WEB"/. "$STAGE/web/"
cp docs/farm-bundle-README.md "$STAGE/README.md"
cp CHANGELOG.md LICENSE NOTICE "$STAGE/"
cp docker/farm-bundle/Dockerfile docker/farm-bundle/compose.yaml docker/farm-bundle/compose.host.yaml "$STAGE/"
cp docker/compose.published.yaml "$STAGE/"
install -m 755 docker/farm-bundle/entrypoint.sh "$STAGE/entrypoint.sh"
for doc in docs/farm-getting-started.md docs/farm-design.md; do
    [ -f "$doc" ] && cp "$doc" "$STAGE/docs/"
done
# The server looks for `web` beside its executable, so the console is found wherever the bundle is unpacked.
{
    echo "EtchRay Farm $VERSION"
    echo
    echo "Built:   $(date -u '+%Y-%m-%d %H:%M UTC')"
    echo "Target:  Linux x86_64 (EtchRay Farm server + web console)"
    if [ -n "$SRC_REPO" ]; then
        echo "Source:  $SRC_REPO${SRC_BRANCH:+ (branch $SRC_BRANCH)}"
    fi
    if [ -n "$COMMIT" ]; then
        echo "Commit:  $COMMIT$MARK"
    fi
    echo "Rust:    $(rustc --version 2>/dev/null || echo unknown)"
    echo
    echo "Run ./etchrayd from this folder, or docker compose up -d --build (see README.md)."
    echo "The web console is in web/; full setup guide is docs/farm-getting-started.md."
} > "$STAGE/BUILD-INFO.txt"

echo "Packing $NAME.tar.gz..."
if ! tar -czf "$TAR" -C "$ROOT/dist" "$NAME"; then
    rm -f "$TAR"
    die "tar could not create $TAR."
fi
rm -rf "$STAGE"

echo "Built $TAR ($(du -h "$TAR" | cut -f1))"
if command -v sha256sum >/dev/null 2>&1; then
    echo "SHA-256: $(sha256sum "$TAR" | cut -d' ' -f1)"
elif command -v shasum >/dev/null 2>&1; then
    echo "SHA-256: $(shasum -a 256 "$TAR" | cut -d' ' -f1)"
fi
echo "Package: $NAME/etchrayd, web/, Dockerfile, compose.yaml, compose.host.yaml, compose.published.yaml, entrypoint.sh, README.md, docs/farm-getting-started.md, CHANGELOG.md, LICENSE, NOTICE, BUILD-INFO.txt"
