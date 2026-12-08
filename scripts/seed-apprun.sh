#!/usr/bin/env bash
# Puts a world-executable AppRun in cargo-packager's AppImage tool cache before it runs.
# cargo-packager 0.11.8 downloads AppRun with mode 0764 and copies it into the AppDir, and current
# appimagetool refuses an AppRun others cannot run; it skips the download when the file exists.
# SEED_APPRUN_URL and SEED_APPRUN_SHA256 override the pinned download, for the offline tests only.
set -euo pipefail

url=${SEED_APPRUN_URL:-https://github.com/tauri-apps/binary-releases/releases/download/apprun-old/AppRun-x86_64}
sha=${SEED_APPRUN_SHA256:-f30140a43a0a59e46db21bdefdf749b9e9f2c6946e92afabbacf98b8ae73fb4f}

# The same cache dir cargo-packager picks: an absolute XDG_CACHE_HOME, else ~/.cache.
cache=${XDG_CACHE_HOME:-}
[[ $cache == /* ]] || cache=$HOME/.cache
dir=$cache/.cargo-packager/AppImage
file=$dir/AppRun-x86_64
mkdir -p "$dir"

# A cached copy is kept only when it is the pinned file; anything else is fetched again and checked
# in a temp file, so a bad download never lands where cargo-packager would trust it.
if [[ ! -f $file ]] || ! echo "$sha  $file" | sha256sum -c --status -; then
  tmp=$(mktemp "$dir/AppRun.XXXXXX")
  trap 'rm -f "$tmp"' EXIT
  curl -fsSL -o "$tmp" "$url"
  if ! echo "$sha  $tmp" | sha256sum -c --status -; then
    echo "seed-apprun: $url does not match the pinned sha256" >&2
    exit 1
  fi
  mv -f "$tmp" "$file"
fi
chmod 0755 "$file"
