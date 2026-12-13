#!/usr/bin/env bash
# Keeps the workspace's shared build folder (see link-workspace.sh) from
# growing without end. ship.sh and clone-workspace.sh run it.
#
# Usage: scripts/trim-build-cache.sh
#
# Cargo never deletes old build files. Each time a crate is built another way
# (other features, another test target, core from GitHub or from the local
# checkout) it keeps a new incremental folder, and a dependency update or a
# new Rust version leaves a full set of compiled crates behind. So this script
# deletes incremental folders no build has used for 7 days, then starts the
# folder over when Rust changes or it's still over 40 GB.

set -euo pipefail

workspace="$(cd "$(dirname "$0")/../.." && pwd)"
cache="$workspace/build-cache"
max_gb=40
unused_days=7

# The accordion repo pins its own Rust version, which can differ from the one
# the other repos use.
rustc_now="$(rustc --version; cd "$workspace/accordion" && rustc --version)"

if [[ -d "$cache" ]]; then
    # Cargo touches a crate's incremental folder on every build that uses it.
    trimmed=0
    while IFS= read -r -d '' incremental; do
        while IFS= read -r -d '' old; do
            rm -rf "$old"
            trimmed=$((trimmed + 1))
        done < <(find "$incremental" -mindepth 1 -maxdepth 1 -type d -mtime +"$unused_days" -print0)
    done < <(find "$cache" -type d -name incremental -prune -print0)
    if [[ $trimmed -gt 0 ]]; then
        echo "trimmed  build-cache ($trimmed incremental folder$([[ $trimmed == 1 ]] || echo s) unused for $unused_days days)"
    fi

    size_gb="$(du -s --block-size=1G "$cache" | cut -f1)"
    if [[ "$(cat "$cache/.rustc-version" 2>/dev/null)" != "$rustc_now" || $size_gb -gt $max_gb ]]; then
        rm -rf "$cache"
        echo "emptied  build-cache (${size_gb} GB; the next build will take longer)"
    fi
fi

mkdir -p "$cache"
echo "$rustc_now" > "$cache/.rustc-version"
