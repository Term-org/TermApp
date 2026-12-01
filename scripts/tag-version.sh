#!/usr/bin/env bash
# tag-version.sh - the Android version that belongs to a release tag.
#
# Usage: scripts/tag-version.sh v1.2.3
#
# Prints two lines, name=1.2.3 and code=1002003.
# versionCode = major * 1000000 + minor * 1000 + patch, so it always grows with the tag.
# Limits: major up to 2099, minor and patch up to 999.

set -euo pipefail

die() {
    echo "tag-version: $*" >&2
    exit 1
}

tag="${1:-}"
pattern='^v(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)$'
if ! [[ "$tag" =~ $pattern ]]; then
    die "the tag must look like v1.2.3 (got: '$tag')"
fi

major="${BASH_REMATCH[1]}"
minor="${BASH_REMATCH[2]}"
patch="${BASH_REMATCH[3]}"
if [ "${#major}" -gt 4 ] || [ "${#minor}" -gt 3 ] || [ "${#patch}" -gt 3 ] || [ "$major" -gt 2099 ]; then
    die "the version is too large (major up to 2099, minor and patch up to 999)"
fi

code=$(( major * 1000000 + minor * 1000 + patch ))
[ "$code" -ge 1 ] || die "v0.0.0 cannot be released"

printf 'name=%s.%s.%s\n' "$major" "$minor" "$patch"
printf 'code=%s\n' "$code"