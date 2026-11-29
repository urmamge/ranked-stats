#!/usr/bin/env bash
# Uploads your comparison data for a season as the shared copy that new installs start from
# (the "comparison-data" release on GitHub). Run it again whenever you want to refresh it, e.g.
# a few weeks into a new season. Needs gh, logged in with push access to the repo.
#
#   scripts/upload-comparison-data.sh 12
set -euo pipefail
season="${1:?which season, e.g. $0 12}"

if [ -n "${APPDATA:-}" ]; then
    dir="$APPDATA/ranked-stats/comparison"
else
    dir="${XDG_DATA_HOME:-$HOME/.local/share}/ranked-stats/comparison"
fi
src="$dir/s$season.v2.jsonl"
[ -f "$src" ] || { echo "No comparison data for season $season ($src)"; exit 1; }

tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
# a match re-downloaded for its step times is saved again further down the file; only the
# newest line for each match is kept (the app ignores the older ones anyway)
tac "$src" | awk -F'[:,]' '!seen[$2]++' | tac > "$tmp/s$season.v2.jsonl"
gzip -9 "$tmp/s$season.v2.jsonl"

if ! gh release view comparison-data >/dev/null 2>&1; then
    gh release create comparison-data --prerelease --latest=false --title "Comparison data" \
        --notes "Shared comparison data the app downloads on first start. Not an app release: get the app from the latest release."
fi
gh release upload comparison-data "$tmp/s$season.v2.jsonl.gz" --clobber
echo "Uploaded season $season: $(gzip -dc "$tmp/s$season.v2.jsonl.gz" | wc -l) matches, $(du -h "$tmp/s$season.v2.jsonl.gz" | cut -f1)"
