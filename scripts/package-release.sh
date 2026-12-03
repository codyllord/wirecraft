#!/usr/bin/env bash
# Package a release archive for this machine's platform into dist/. Run by CI on a tag,
# or by hand after `cargo build --release` and scripts/build-necpp.sh.
# Linux: wirecraft-<v>-linux-<arch>.tar.gz. macOS: wirecraft-<v>-macos-<arch>.zip (app bundle).
set -euo pipefail

usage() {
    echo "usage: package-release.sh <version> [--dry-run]"
}

main() {
    local version=${1:-} dry=${2:-}
    case $version in
        -h | --help)
            usage
            return 0
            ;;
        "")
            usage >&2
            return 2
            ;;
    esac
    [[ -z $dry || $dry == --dry-run ]] || {
        usage >&2
        return 2
    }

    local root prefix os arch name stage
    root=$(cd "$(dirname "$0")/.." && pwd)
    prefix=${WIRECRAFT_NECPP_PREFIX:-$HOME/.local/opt/necpp-2.3.5}
    case $(uname -s) in
        Linux) os=linux ;;
        Darwin) os=macos ;;
        *)
            echo "unsupported OS $(uname -s)" >&2
            return 1
            ;;
    esac
    arch=$(uname -m)
    [[ $arch == aarch64 ]] && arch=arm64
    name=wirecraft-$version-$os-$arch
    if [[ -n $dry ]]; then
        echo "would package $name from $root/target/release and $prefix into $root/dist"
        return 0
    fi

    for f in "$root/target/release/wirecraft" "$root/target/release/wirecraft-gui" \
        "$root/target/release/wirecraft-mcp" "$prefix/bin/nec2++" "$prefix/COPYING"; do
        [[ -f $f ]] || {
            echo "missing $f (cargo build --release; scripts/build-necpp.sh)" >&2
            return 1
        }
    done

    mkdir -p "$root/dist"
    stage=$(mktemp -d)
    # expand now: $stage is local and gone by the time EXIT fires
    trap "rm -rf '$stage'" EXIT
    local top=$stage/$name
    mkdir -p "$top/licenses"
    cp "$root/README.md" "$root/LICENSE-MIT" "$root/LICENSE-APACHE" \
        "$root/packaging/THIRD-PARTY.md" "$top/"
    cp "$prefix/COPYING" "$top/licenses/necpp-COPYING"
    cp -R "$root/examples" "$top/examples"

    if [[ $os == linux ]]; then
        install -m 755 "$root/target/release/wirecraft" "$root/target/release/wirecraft-gui" \
            "$root/target/release/wirecraft-mcp" "$prefix/bin/nec2++" "$top/"
        tar -C "$stage" -czf "$root/dist/$name.tar.gz" "$name"
        echo "$root/dist/$name.tar.gz"
    else
        local app=$top/wirecraft.app
        mkdir -p "$app/Contents/MacOS" "$top/cli"
        sed "s/@VERSION@/$version/" "$root/packaging/macos/Info.plist" >"$app/Contents/Info.plist"
        install -m 755 "$root/target/release/wirecraft-gui" "$prefix/bin/nec2++" "$app/Contents/MacOS/"
        install -m 755 "$root/target/release/wirecraft" "$root/target/release/wirecraft-mcp" \
            "$prefix/bin/nec2++" "$top/cli/"
        # ad-hoc signature: Apple Silicon refuses to run unsigned code
        codesign --force --deep --sign - "$app"
        codesign --force --sign - "$top/cli/wirecraft" "$top/cli/wirecraft-mcp" "$top/cli/nec2++"
        ditto -c -k --keepParent "$top" "$root/dist/$name.zip"
        echo "$root/dist/$name.zip"
    fi
}

main "$@"
