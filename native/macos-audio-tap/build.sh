#!/bin/sh
# Builds the system audio capture helper (macOS 14.2+). Needs Xcode Command Line Tools.
set -e
cd "$(dirname "$0")"
mkdir -p .build
swiftc -O -swift-version 5 -target "$(uname -m)-apple-macos14.2" \
  main.swift -o .build/foxai-audio-tap \
  -Xlinker -sectcreate -Xlinker __TEXT -Xlinker __info_plist -Xlinker Info.plist
# Ad-hoc signature with a stable identifier so macOS remembers the permission.
codesign --force --sign - --identifier com.foxai.audio-tap .build/foxai-audio-tap

# Place the helper next to the foxai-app dev binary so that
# `cargo run -p foxai-app` (from the workspace root) finds it. See
# crates/foxai-app/README.md.
REPO_ROOT="$(cd ../.. && pwd)"
TARGET_DIR="${CARGO_TARGET_DIR:-$REPO_ROOT/target}"
mkdir -p "$TARGET_DIR/debug"
cp .build/foxai-audio-tap "$TARGET_DIR/debug/foxai-audio-tap"

echo "built native/macos-audio-tap/.build/foxai-audio-tap"
echo "installed $TARGET_DIR/debug/foxai-audio-tap"
