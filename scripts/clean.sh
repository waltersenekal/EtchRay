#!/bin/sh
# Removes EtchRay build outputs.
#
#   sh scripts/clean.sh          remove target/ (every profile, cross builds included)
#   sh scripts/clean.sh -n       dry run: report what would go, remove nothing
#   sh scripts/clean.sh -k       keep the cross-compile caches (target/xwin-cache, target/tools)
#   sh scripts/clean.sh -a       also remove gitignored scratch dirs and __pycache__
#
# `git clean` is deliberately not used anywhere here: it would also delete uncommitted work,
# and this repo keeps notes and edits uncommitted by default.
set -eu

cd "$(dirname "$0")/.."

DRY_RUN=0
ALL=0
KEEP_CACHES=0

while [ $# -gt 0 ]; do
    case $1 in
        -n|--dry-run) DRY_RUN=1 ;;
        -a|--all) ALL=1 ;;
        -k|--keep-caches) KEEP_CACHES=1 ;;
        -h|--help) sed -n '2,10p' "$0" | sed 's/^# \{0,1\}//'; exit 0 ;;
        *) echo "clean.sh: unknown option: $1 (try -h)" >&2; exit 2 ;;
    esac
    shift
done

# Refuse to run anywhere but a checkout, and never against / or $HOME.
[ -f Cargo.toml ] || { echo "clean.sh: no Cargo.toml in $(pwd -P), refusing" >&2; exit 1; }
root=$(pwd -P)
[ "$root" = / ] && { echo "clean.sh: refusing to clean /" >&2; exit 1; }
[ "$root" = "${HOME:-/nonexistent}" ] && { echo "clean.sh: refusing to clean \$HOME" >&2; exit 1; }

size_of() {
    if [ -e "$1" ]; then du -sh "$1" 2>/dev/null | cut -f1; else echo "-"; fi
}

freed=0
remove() {
    [ -e "$1" ] || return 0
    printf '  %-34s %8s\n' "$1" "$(size_of "$1")"
    if [ "$DRY_RUN" -eq 0 ]; then rm -rf -- "$1"; fi
}

echo "clean.sh: $root"
[ "$DRY_RUN" -eq 1 ] && echo "DRY RUN — nothing will be removed"

echo "build outputs:"
if [ -d target ] && [ "$KEEP_CACHES" -eq 1 ]; then
    for entry in target/* target/.[!.]*; do
        [ -e "$entry" ] || continue
        case $(basename "$entry") in
            xwin-cache|tools)
                printf '  %-34s %8s  (kept)\n' "$entry" "$(size_of "$entry")"
                continue
                ;;
        esac
        remove "$entry"
    done
else
    remove target
fi
remove dist

if [ "$ALL" -eq 1 ]; then
    echo "scratch (regenerable):"
    for p in .manual-venv .shots diagnostics test_files; do
        remove "$p"
    done
    # Skip the scratch trees: they are removed wholesale above, so walking their venv is noise.
    find . -name __pycache__ -type d \
        -not -path './target/*' -not -path './.git/*' \
        -not -path './diagnostics/*' -not -path './.manual-venv/*' \
        -print 2>/dev/null |
        while IFS= read -r d; do remove "$d"; done
fi

if [ "$DRY_RUN" -eq 1 ]; then
    echo "Nothing removed. Re-run without -n to delete."
    echo "Available now: $(df -h . | tail -1 | awk '{print $4}') (unchanged)"
else
    echo "Available now: $(df -h . | tail -1 | awk '{print $4}')"
fi
