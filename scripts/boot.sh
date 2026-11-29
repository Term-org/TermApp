#!/usr/bin/env bash
# boot.sh - the boot files (a static busybox) that are embedded in the app.
#
# Usage:
#   scripts/boot.sh pin <tag>   download a TermBoot release and write its checksums to boot.toml
#   scripts/boot.sh fetch       download the files named in boot.toml into app/src/main/assets/boot/

set -euo pipefail

die() {
    echo "boot: $*" >&2
    exit 1
}

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
toml="$root/boot.toml"
assets="$root/app/src/main/assets/boot"
repo="Term-org/TermBoot"
files=(busybox-aarch64 applets-aarch64.txt busybox-arm applets-arm.txt busybox-x86_64 applets-x86_64.txt)

download() {
    local tag="$1" name="$2" dest="$3"
    curl -fsSL --retry 5 --retry-delay 5 --retry-all-errors --connect-timeout 20 --max-time 300 \
        -o "$dest" "https://github.com/$repo/releases/download/$tag/$name"
}

target() {
    case "$1" in
        busybox-aarch64) echo "arm64-v8a/busybox" ;;
        applets-aarch64.txt) echo "arm64-v8a/applets.txt" ;;
        busybox-arm) echo "armeabi-v7a/busybox" ;;
        applets-arm.txt) echo "armeabi-v7a/applets.txt" ;;
        busybox-x86_64) echo "x86_64/busybox" ;;
        applets-x86_64.txt) echo "x86_64/applets.txt" ;;
        *) die "unknown boot file: $1" ;;
    esac
}

pin() {
    local tag="${1:-}" tmp name sha listed
    [[ "$tag" =~ ^termboot-[0-9A-Za-z._-]+$ ]] || die "usage: boot.sh pin <termboot-tag>"
    tmp="$(mktemp -d)"
    trap 'rm -rf "$tmp"' EXIT

    download "$tag" SHA256SUMS "$tmp/SHA256SUMS" || die "could not download SHA256SUMS from $tag"
    {
        echo "# TermBoot release that is embedded in the app. Written by scripts/boot.sh pin."
        echo "tag = \"$tag\""
        echo
        echo "[sha256]"
        for name in "${files[@]}"; do
            download "$tag" "$name" "$tmp/$name" || die "could not download $name from $tag"
            sha="$(sha256sum "$tmp/$name" | cut -d' ' -f1)"
            listed="$(awk -v n="$name" '$2 == n { print $1 }' "$tmp/SHA256SUMS")"
            if [ "$sha" != "$listed" ]; then
                die "$name does not match the SHA256SUMS of the release"
            fi
            echo "$name = \"$sha\""
        done
    } > "$toml.new"
    mv "$toml.new" "$toml"
    echo "wrote $toml; review the change and commit it"
}

fetch() {
    local tag name sha dest actual
    [ -f "$toml" ] || die "boot.toml was not found; run: bash scripts/boot.sh pin <termboot-tag>"
    tag="$(sed -n 's/^tag = "\(termboot-[0-9A-Za-z._-]*\)"$/\1/p' "$toml")"
    [ -n "$tag" ] || die "boot.toml has no tag"

    for name in "${files[@]}"; do
        sha="$(sed -n "s/^$name = \"\([0-9a-f]\{64\}\)\"\$/\1/p" "$toml")"
        [ -n "$sha" ] || die "boot.toml has no checksum for $name; pin a release that has it"
        dest="$assets/$(target "$name")"
        if [ -f "$dest" ] && [ "$(sha256sum "$dest" | cut -d' ' -f1)" = "$sha" ]; then
            continue
        fi
        mkdir -p "$(dirname "$dest")"
        download "$tag" "$name" "$dest.part" || die "could not download $name from $tag"
        actual="$(sha256sum "$dest.part" | cut -d' ' -f1)"
        if [ "$actual" != "$sha" ]; then
            rm -f "$dest.part"
            die "checksum mismatch for $name: expected $sha but got $actual"
        fi
        mv "$dest.part" "$dest"
    done
    echo "the boot files ($tag) are ready in $assets"
}

case "${1:-}" in
    pin)
        shift
        pin "$@"
        ;;
    fetch)
        fetch
        ;;
    *)
        die "usage: boot.sh pin <tag> | boot.sh fetch"
        ;;
esac