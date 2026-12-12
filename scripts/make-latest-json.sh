#!/usr/bin/env bash
# Write dist/latest.json from the packaged release artifacts.
#
# Usage: scripts/make-latest-json.sh <version> <base_url> <dist_dir>
#
# The website's install.sh reads this file, and so does `finalclues update`. Only
# platforms whose tarball or zip exists in <dist_dir> are included.
#
# The output format is exactly:
#   {"version": "0.1.0", "released_at": "<RFC3339 UTC>",
#    "platforms": {"macos-arm64": {"url": "...", "sha256": "..."}, ...}}
set -euo pipefail

if [ "$#" -ne 3 ]; then
  echo "usage: $0 <version> <base_url> <dist_dir>" >&2
  exit 2
fi

version="$1"
base_url="${2%/}"
dist_dir="$3"

if [ -z "$base_url" ]; then
  echo "error: base_url must not be empty" >&2
  exit 2
fi
case "$base_url" in
  https://*) ;;
  *)
    echo "error: base_url must start with https:// (got '$base_url')" >&2
    exit 2
    ;;
esac

if [ ! -d "$dist_dir" ]; then
  echo "error: dist directory '$dist_dir' does not exist" >&2
  exit 1
fi

released_at="$(date -u +%Y-%m-%dT%H:%M:%SZ)"

sha256_of() {
  if command -v shasum >/dev/null 2>&1; then
    shasum -a 256 "$1" | awk '{print $1}'
  else
    sha256sum "$1" | awk '{print $1}'
  fi
}

platforms=""
append_platform() {
  key="$1"
  url="$2"
  sha="$3"
  entry="\"$key\": {\"url\": \"$url\", \"sha256\": \"$sha\"}"
  if [ -n "$platforms" ]; then
    platforms="$platforms, $entry"
  else
    platforms="$entry"
  fi
}

for arch in arm64 x64; do
  tarball="$dist_dir/finalclues-$version-macos-$arch.tar.gz"
  if [ ! -f "$tarball" ]; then
    echo "skipping macos-$arch: no artifact at $tarball" >&2
    continue
  fi
  sha="$(sha256_of "$tarball")"
  url="$base_url/releases/$version/finalclues-$version-macos-$arch.tar.gz"
  append_platform "macos-$arch" "$url" "$sha"
done

windows_zip="$dist_dir/finalclues-$version-windows-x64.zip"
if [ -f "$windows_zip" ]; then
  sha="$(sha256_of "$windows_zip")"
  url="$base_url/releases/$version/finalclues-$version-windows-x64.zip"
  append_platform "windows-x64" "$url" "$sha"
else
  echo "skipping windows-x64: no artifact at $windows_zip" >&2
fi

if [ -z "$platforms" ]; then
  echo "error: no release artifacts for version $version in $dist_dir" >&2
  exit 1
fi

json="{\"version\": \"$version\", \"released_at\": \"$released_at\", \"platforms\": {$platforms}}"
printf '%s\n' "$json" > "$dist_dir/latest.json"
echo "wrote $dist_dir/latest.json"
