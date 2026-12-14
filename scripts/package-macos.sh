#!/usr/bin/env bash
# Build and package a macOS release of FinalClues.
#
# Usage: scripts/package-macos.sh <version> <arch>
#   <version>  version without the leading `v`, for example 0.1.0
#   <arch>     arm64 or x64
#
# Output:
#   dist/finalclues-<version>-macos-<arch>.tar.gz
#   dist/finalclues-<version>-macos-<arch>.tar.gz.sha256
#
# The tarball contains `finalclues`, the `fclues` short-name symlink and
# `FinalClues.app` at its root, which is what `finalclues update` and the
# website's install.sh expect.
#
# Environment:
#   MACOS_SIGN_IDENTITY  codesign identity (for example
#                        "Developer ID Application: FinalClues (TEAMID)").
#                        When unset the build is ad-hoc signed. Users launch
#                        FinalClues through the `fclues` CLI, so Screen
#                        Recording and Microphone permissions belong to their
#                        terminal app and survive updates. Only launching
#                        FinalClues.app directly (Finder/open) attributes the
#                        permissions to the app itself, and those reset on each
#                        ad-hoc-signed update.
set -euo pipefail

usage() {
  echo "usage: $0 <version> <arch>" >&2
  echo "  <version>  version without the leading v, e.g. 0.1.0" >&2
  echo "  <arch>     arm64 or x64" >&2
}

if [ "$#" -ne 2 ]; then
  usage
  exit 2
fi

version="$1"
arch="$2"

case "$arch" in
  arm64)
    target="aarch64-apple-darwin"
    swift_arch="arm64"
    ;;
  x64)
    target="x86_64-apple-darwin"
    swift_arch="x86_64"
    ;;
  *)
    echo "error: unknown arch '$arch' (expected arm64 or x64)" >&2
    exit 2
    ;;
esac

repo_root="$(cd "$(dirname "$0")/.." && pwd)"
cd "$repo_root"

# Either form of tauri-cli works: `cargo tauri` (cargo install) or `tauri`
# (the prebuilt npm @tauri-apps/cli, which the release workflow uses).
if command -v cargo-tauri >/dev/null 2>&1; then
  tauri_cmd=(cargo tauri)
elif command -v tauri >/dev/null 2>&1; then
  tauri_cmd=(tauri)
else
  echo "error: tauri-cli is not installed." >&2
  echo "Install it with: cargo install tauri-cli --locked" >&2
  echo "  (or the prebuilt: npm install -g @tauri-apps/cli)" >&2
  exit 1
fi

echo "==> Building finalclues ($target)"
cargo build --release --target "$target" -p foxai-cli

echo "==> Building the FinalClues.app bundle ($target)"
# tauri-cli resolves the app from its working directory, so build from the app
# crate; the workspace target directory stays at the repository root.
( cd crates/foxai-app && "${tauri_cmd[@]}" build --bundles app --target "$target" )

bundle_dir=""
for candidate in \
  "target/$target/release/bundle/macos" \
  "crates/foxai-app/target/$target/release/bundle/macos"; do
  if [ -d "$candidate" ]; then
    bundle_dir="$candidate"
    break
  fi
done
if [ -z "$bundle_dir" ]; then
  echo "error: no bundle directory was produced for $target" >&2
  exit 1
fi

app_source=""
for candidate in "$bundle_dir"/*.app; do
  if [ -d "$candidate" ]; then
    app_source="$candidate"
    break
  fi
done
if [ -z "$app_source" ]; then
  echo "error: no .app bundle was produced in $bundle_dir" >&2
  exit 1
fi

echo "==> Building the audio helper ($swift_arch)"
native_dir="native/macos-audio-tap"
helper_dir="$native_dir/.build"
mkdir -p "$helper_dir"
helper="$helper_dir/finalclues-audio-tap-$arch"
# The helper uses the macOS 14.2 Core Audio process-tap API, so both arches
# target macOS 14.2; a lower deployment target does not compile. Cross-building
# to x86_64 from an arm64 host works because Xcode ships the x86_64 SDK slice.
swiftc -O -swift-version 5 -target "$swift_arch-apple-macos14.2" \
  "$native_dir/main.swift" -o "$helper" \
  -Xlinker -sectcreate -Xlinker __TEXT -Xlinker __info_plist -Xlinker "$native_dir/Info.plist"
# Ad-hoc signature with a stable identifier so macOS remembers the permission.
codesign --force --sign - --identifier com.finalclues.audio-tap "$helper"

echo "==> Staging the archive"
dist_dir="dist"
staging="$dist_dir/staging-macos-$arch"
rm -rf "$staging"
mkdir -p "$staging"
cp "target/$target/release/finalclues" "$staging/finalclues"
ln -sf finalclues "$staging/fclues"
cp -R "$app_source" "$staging/FinalClues.app"
cp "$helper" "$staging/FinalClues.app/Contents/MacOS/finalclues-audio-tap"

echo "==> Signing"
if [ -n "${MACOS_SIGN_IDENTITY:-}" ]; then
  sign_args=(--force --deep --options runtime --sign "$MACOS_SIGN_IDENTITY")
else
  sign_args=(--force --deep --options runtime --sign -)
  echo "warning: MACOS_SIGN_IDENTITY is not set; signing ad-hoc." >&2
  echo "warning: permissions belong to the terminal app when FinalClues is launched with \`fclues start\`, so they survive ad-hoc-signed updates." >&2
  echo "warning: launching FinalClues.app directly (Finder/open) attributes the permissions to the app, and those reset on every ad-hoc-signed update." >&2
fi
codesign "${sign_args[@]}" --entitlements crates/foxai-app/entitlements.plist "$staging/FinalClues.app"
codesign "${sign_args[@]}" "$staging/finalclues"

echo "==> Creating the tarball"
mkdir -p "$dist_dir"
tarball="$dist_dir/finalclues-$version-macos-$arch.tar.gz"
rm -f "$tarball" "$tarball.sha256"
( cd "$staging" && tar -czf "$repo_root/$tarball" finalclues fclues FinalClues.app )
rm -rf "$staging"

if command -v shasum >/dev/null 2>&1; then
  ( cd "$dist_dir" && shasum -a 256 "$(basename "$tarball")" > "$(basename "$tarball").sha256" )
else
  ( cd "$dist_dir" && sha256sum "$(basename "$tarball")" > "$(basename "$tarball").sha256" )
fi

echo "==> Done"
echo "$tarball"
echo "$tarball.sha256"
