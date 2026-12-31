#!/usr/bin/env bash
# Builds Accordion's container image from a signed release (decision 27).
#
#   scripts/build-image.sh <version> [docker buildx options...]
#
# Downloads the release's .deb files, SHA256SUMS, and SHA256SUMS.sig from
# GitHub, adds this repo's release key and the image's start script, and
# builds packaging/container/Dockerfile with them. The build checks the
# signature before it installs anything, so an unsigned or changed release
# fails. With no options it builds this machine's architecture and loads the
# image as accordion:<version>; CI passes --platform and --push instead.
#
# Set ACCORDION_RELEASE_FILES to a folder that already has the release's
# files, to skip the download.
set -euo pipefail

die() {
    echo "$*" >&2
    exit 1
}

[[ $# -ge 1 ]] || die "Usage: scripts/build-image.sh <version> [docker buildx options...]"
version="${1#v}"
shift
[[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || die "\"$version\" isn't a version such as 0.8.2."

repo="$(cd "$(dirname "$0")/.." && pwd)"
context="$(mktemp -d)"
trap 'rm -rf "$context"' EXIT

files=(SHA256SUMS SHA256SUMS.sig "accordion_${version}_amd64.deb" "accordion_${version}_arm64.deb")
if [[ -n "${ACCORDION_RELEASE_FILES:-}" ]]; then
    for file in "${files[@]}"; do
        cp "$ACCORDION_RELEASE_FILES/$file" "$context/" \
            || die "ACCORDION_RELEASE_FILES has no $file."
    done
else
    command -v gh >/dev/null || die "Downloading the release needs GitHub's gh command."
    patterns=()
    for file in "${files[@]}"; do
        patterns+=(--pattern "$file")
    done
    gh release download "v$version" --repo accordion-suite/accordion --dir "$context" "${patterns[@]}" \
        || die "Couldn't download release v$version. It has to be published and signed first."
fi

cp "$repo/packaging/release-key.pem" "$repo/packaging/container/start" "$context/"

if [[ $# -eq 0 ]]; then
    set -- --load --tag "accordion:$version"
fi
docker buildx build --file "$repo/packaging/container/Dockerfile" \
    --build-arg "VERSION=$version" "$@" "$context"
