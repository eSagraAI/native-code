#!/usr/bin/env bash
# Builds Native Code for this Linux machine and packs it: a tarball, a .deb and an
# AppImage in --out. It publishes nothing.
#
#   scripts/package-linux.sh [--out DIR]
#
# Build on the oldest distribution to support, because glibc is only forward
# compatible; scripts/linux/Dockerfile is Ubuntu 20.04 with every tool in place.
# NATIVE_CODE_UPDATER_PUBKEY turns on the updater, as in the Windows release.
set -euo pipefail
cd "$(dirname "$0")/.."

out=dist/linux
while [ $# -gt 0 ]; do
  case "$1" in
    --out) out="${2:?--out needs a folder}"; shift 2 ;;
    *) echo "Unknown option: $1" >&2; exit 2 ;;
  esac
done
[ "$(uname -s)" = Linux ] || { echo 'The Linux packages are built on Linux.' >&2; exit 1; }
arch="$(uname -m)"

manifest=crates/native-code-gpui/Cargo.toml
export CARGO_PROFILE_RELEASE_STRIP=symbols
cargo build --locked --release --manifest-path "$manifest" -p native-code-gpui
binary="${CARGO_TARGET_DIR:-crates/native-code-gpui/target}/release/native-code"

stage="$(mktemp -d)"
trap 'rm -rf "$stage"' EXIT
node scripts/package-native.mjs linux "$binary" "$stage" "$arch"
mkdir -p "$out"
for file in "$stage"/*.tar.gz "$stage"/*.deb "$stage"/*.AppImage; do
  name="$(basename "$file")"
  cp "$file" "$out/$name"
  (cd "$out" && sha256sum "$name" > "$name.sha256")
  cat "$out/$name.sha256"
done
