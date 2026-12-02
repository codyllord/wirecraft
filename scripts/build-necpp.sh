#!/usr/bin/env bash
# Build a pinned necpp and install its nec2++ executable. Run by hand.
# Needs git, cmake, g++. Writes only under $PREFIX (and a temp dir).
set -euo pipefail

REPO=https://github.com/tmolteno/necpp
TAG=v2.3.5
COMMIT=507341f6624b85aae79e3abc978d0f9ff32ddc60
PREFIX=${WIRECRAFT_NECPP_PREFIX:-$HOME/.local/opt/necpp-2.3.5}

usage() {
    echo "usage: build-necpp.sh [--dry-run]"
}

main() {
    case ${1:-} in
        "") ;;
        --dry-run)
            echo "would build $REPO $TAG ($COMMIT) into $PREFIX"
            return 0
            ;;
        -h | --help)
            usage
            return 0
            ;;
        *)
            usage >&2
            return 2
            ;;
    esac

    work=$(mktemp -d)
    trap 'rm -rf "$work"' EXIT
    git clone -q --depth 1 --branch "$TAG" "$REPO" "$work/src"
    got=$(git -C "$work/src" rev-parse HEAD)
    if [[ $got != "$COMMIT" ]]; then
        echo "tag $TAG is $got, expected $COMMIT; refusing to build" >&2
        return 1
    fi
    # tests off: they download Catch2 at configure time
    cmake -S "$work/src" -B "$work/build" -DCMAKE_BUILD_TYPE=Release \
        -DNECPP_BUILD_TESTS=OFF -DBUILD_SHARED_LIBS=OFF
    cmake --build "$work/build" --target nec2++ -j "$(nproc 2>/dev/null || sysctl -n hw.ncpu)"
    # no install -D: BSD install (macOS) reads -D as a destdir
    mkdir -p "$PREFIX/bin"
    install -m 755 "$(find "$work/build" -type f -name 'nec2++' | head -1)" "$PREFIX/bin/nec2++"
    install -m 644 "$work/src/COPYING" "$PREFIX/COPYING"
    echo "installed $PREFIX/bin/nec2++"
}

main "$@"
