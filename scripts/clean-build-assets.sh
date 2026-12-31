#!/bin/sh
set -eu

usage() {
    printf '%s\n' 'Usage: scripts/clean-build-assets.sh [--dry-run]'
}

case ${1-} in
    --dry-run) dry_run=1; shift ;;
    --help|-h) usage; exit 0 ;;
    *) dry_run=0 ;;
esac
if [ "$#" -ne 0 ]; then
    usage >&2
    exit 2
fi

workspace=$(CDPATH='' cd -P -- "$(dirname -- "$0")/.." && pwd -P)

remove_directory() {
    directory=$1
    [ -d "$directory" ] || return 0
    # Skip symlinked directories and paths with symlinked parents.
    [ "$(CDPATH='' cd -P -- "$directory" && pwd -P)" = "$directory" ] || return 0
    [ -O "$directory" ] || return 0
    if [ "$dry_run" -eq 1 ]; then
        du -sh "$directory"
    else
        printf 'Removing %s\n' "$directory"
        rm -rf -- "$directory"
    fi
}

clean_cargo_profiles() {
    cache=$1
    [ -f "$cache/CACHEDIR.TAG" ] || return 0
    grep -qxF 'Signature: 8a477f597d28d172789f06886806bc55' "$cache/CACHEDIR.TAG" || return 0
    for profile in debug release; do
        [ -d "$cache/$profile/.fingerprint" ] || continue
        remove_directory "$cache/$profile"
    done
}

clean_cargo_profiles "$workspace/target"
remove_directory "$workspace/.build/arm64-apple-macosx"
remove_directory "$workspace/.build/module-cache"

if [ -d "$workspace/.build" ] &&
    [ "$(CDPATH='' cd -P -- "$workspace/.build" && pwd -P)" = "$workspace/.build" ]; then
    for profile in debug release; do
        link="$workspace/.build/$profile"
        if [ -L "$link" ] && [ "$(readlink "$link")" = "arm64-apple-macosx/$profile" ]; then
            if [ "$dry_run" -eq 1 ]; then
                printf 'Swift build symlink: %s\n' "$link"
            elif [ ! -e "$link" ]; then
                rm -- "$link"
            fi
        fi
    done
fi

# Inspect the known Scribbler temporary Cargo layouts without deleting their parent directories.
for cache in /private/tmp/scribbler-*-target /private/tmp/scribbler-*/target \
    /private/tmp/scribbler-*/build/target /private/tmp/scribbler-*/work/target; do
    clean_cargo_profiles "$cache"
done
