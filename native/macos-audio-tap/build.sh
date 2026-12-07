#!/bin/sh
# Builds the system audio capture helper (macOS 14.2+). Needs Xcode Command Line Tools.
set -e
cd "$(dirname "$0")"
mkdir -p .build
swiftc -O -swift-version 5 -target "$(uname -m)-apple-macos14.2" \
  main.swift -o .build/finalclues-audio-tap \
  -Xlinker -sectcreate -Xlinker __TEXT -Xlinker __info_plist -Xlinker Info.plist
# Ad-hoc signature with a stable identifier so macOS remembers the permission.
codesign --force --sign - --identifier com.finalclues.audio-tap .build/finalclues-audio-tap

# Place the helper next to the foxai-app dev binary so that
# `cargo run -p foxai-app` (from the workspace root) finds it. See
# crates/foxai-app/README.md.
REPO_ROOT="$(cd ../.. && pwd)"
TARGET_DIR="${CARGO_TARGET_DIR:-$REPO_ROOT/target}"
mkdir -p "$TARGET_DIR/debug"
cp .build/finalclues-audio-tap "$TARGET_DIR/debug/finalclues-audio-tap"

echo "built native/macos-audio-tap/.build/finalclues-audio-tap"
echo "installed $TARGET_DIR/debug/finalclues-audio-tap"
