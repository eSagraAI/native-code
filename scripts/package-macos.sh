#!/usr/bin/env bash
# Builds Native Code for macOS and packs it in --out: a .dmg and a .zip of the
# app or, with a Developer ID, the .app.tar.gz the updater installs instead of
# the .zip. It publishes nothing.
#
#   scripts/package-macos.sh [--out DIR] [--arch x64|arm64]
#
# --arch builds for the other processor after `rustup target add`.
# Signing: APPLE_SIGNING_IDENTITY plus APPLE_API_KEY_PATH, APPLE_API_KEY and
# APPLE_API_ISSUER to notarize; without them the app is signed ad hoc.
# NATIVE_CODE_UPDATER_PUBKEY turns on the updater, as in the Windows release.
set -euo pipefail
cd "$(dirname "$0")/.."

out=dist/macos
arch="$(uname -m)"
while [ $# -gt 0 ]; do
  case "$1" in
    --out) out="${2:?--out needs a folder}"; shift 2 ;;
    --arch) arch="${2:?--arch needs x64 or arm64}"; shift 2 ;;
    *) echo "Unknown option: $1" >&2; exit 2 ;;
  esac
done
[ "$(uname -s)" = Darwin ] || { echo 'The macOS packages are built on macOS.' >&2; exit 1; }
case "$arch" in
  x64|x86_64) arch=x86_64 ;;
  arm64|aarch64) arch=aarch64 ;;
  *) echo "Unknown architecture: $arch" >&2; exit 2 ;;
esac

manifest=crates/native-code-gpui/Cargo.toml
export CARGO_PROFILE_RELEASE_STRIP=symbols
# The oldest macOS with ScreenCaptureKit; Info.plist declares the same one.
# Keep in sync with scripts/package-host.sh and LSMinimumSystemVersion.
export MACOSX_DEPLOYMENT_TARGET=12.3
cargo build --locked --release --manifest-path "$manifest" -p native-code-gpui --bin native-code \
  --target "$arch-apple-darwin"
binary="${CARGO_TARGET_DIR:-crates/native-code-gpui/target}/$arch-apple-darwin/release/native-code"

stage="$(mktemp -d)"
trap 'rm -rf "$stage"' EXIT
node scripts/package-native.mjs macos "$binary" "$stage" "$arch"
mkdir -p "$out"
for file in "$stage"/NativeCode_*; do
  name="$(basename "$file")"
  cp "$file" "$out/$name"
  (cd "$out" && shasum -a 256 "$name" > "$name.sha256")
  cat "$out/$name.sha256"
done
