#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/.."
target="${CARGO_TARGET_DIR:-target}"
lib=libkite_ext_json.dylib
mkdir -p dist
stage="$(mktemp -d "$PWD/dist/.macos-XXXXXXXX")"
trap 'rm -rf "$stage"' EXIT
lipo -create "$target/aarch64-apple-darwin/release/$lib" \
    "$target/x86_64-apple-darwin/release/$lib" -output "$stage/$lib"
archs="$(lipo -archs "$stage/$lib")"
[[ " $archs " == *" x86_64 "* && " $archs " == *" arm64 "* ]] || {
    echo "缺少目标架构：$archs" >&2
    exit 1
}
codesign --force --sign "${KITE_CODESIGN_IDENTITY:--}" "$stage/$lib"
codesign --verify --strict --all-architectures "$stage/$lib"
zip -qj "$stage/kite-ext-json-macos-universal.zip" "$stage/$lib"
mv "$stage/kite-ext-json-macos-universal.zip" dist/
