#!/usr/bin/env bash
# Builds Native Code Host for this machine and packs it as the desktop's SSH
# setup expects it: native-code-host-<os>-<arch>.tar.gz plus its SHA-256.
#
#   scripts/package-host.sh [--out DIR] [--arch x64|arm64]
#
# --arch cross-compiles for the other architecture: arm64 on an Intel Mac, or
# arm64 on x64 Linux with gcc-aarch64-linux-gnu.
set -euo pipefail
cd "$(dirname "$0")/.."

out=dist/host
arch=
while [ $# -gt 0 ]; do
  case "$1" in
    --out) out="${2:?--out needs a folder}"; shift 2 ;;
    --arch) arch="${2:?--arch needs x64 or arm64}"; shift 2 ;;
    *) echo "Unknown option: $1" >&2; exit 2 ;;
  esac
done

case "$(uname -s)" in
  Darwin) os=darwin; triple=apple-darwin ;;
  Linux) os=linux; triple=unknown-linux-gnu ;;
  *) echo 'Native Code Host is built on macOS or Linux.' >&2; exit 1 ;;
esac
case "$(uname -m)" in
  x86_64|amd64) native=x64 ;;
  arm64|aarch64) native=arm64 ;;
  *) echo "Unsupported architecture: $(uname -m)" >&2; exit 1 ;;
esac
arch="${arch:-$native}"
case "$arch" in
  x64) triple="x86_64-$triple" ;;
  arm64) triple="aarch64-$triple" ;;
  *) echo '--arch is x64 or arm64' >&2; exit 2 ;;
esac
if [ "$arch" != "$native" ]; then
  if command -v rustup >/dev/null 2>&1 && ! rustup target list --installed | grep -qx "$triple"; then
    echo "Falta el target de Rust $triple. Añádelo con: rustup target add $triple" >&2
    exit 1
  fi
  if [ "$os" = darwin ]; then
    if ! xcrun --sdk macosx --show-sdk-path >/dev/null 2>&1; then
      echo 'Hace falta Xcode Command Line Tools con el SDK de macOS: xcode-select --install' >&2
      exit 1
    fi
  fi
  if [ "$os" = linux ]; then
    case "$triple" in
      aarch64-unknown-linux-gnu)
        linker="${CC_aarch64_unknown_linux_gnu:-${CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER:-aarch64-linux-gnu-gcc}}"
        ar="${AR_aarch64_unknown_linux_gnu:-aarch64-linux-gnu-ar}"
        ;;
      x86_64-unknown-linux-gnu)
        linker="${CC_x86_64_unknown_linux_gnu:-${CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_LINKER:-x86_64-linux-gnu-gcc}}"
        ar="${AR_x86_64_unknown_linux_gnu:-x86_64-linux-gnu-ar}"
        ;;
      *)
        echo "No hay herramientas cruzadas conocidas para $triple." >&2
        exit 1
        ;;
    esac
    if ! command -v "$linker" >/dev/null 2>&1; then
      echo "No se encontró '$linker'. Para Linux $arch instala el compilador cruzado (en Debian/Ubuntu para arm64: gcc-aarch64-linux-gnu g++-aarch64-linux-gnu) o define CC_<triple> / CARGO_TARGET_<TRIPLE>_LINKER." >&2
      exit 1
    fi
    case "$triple" in
      aarch64-unknown-linux-gnu)
        export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER="$linker"
        export CC_aarch64_unknown_linux_gnu="$linker"
        export AR_aarch64_unknown_linux_gnu="$ar"
        ;;
      x86_64-unknown-linux-gnu)
        export CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_LINKER="$linker"
        export CC_x86_64_unknown_linux_gnu="$linker"
        export AR_x86_64_unknown_linux_gnu="$ar"
        ;;
    esac
  fi
fi

manifest=crates/native-code-gpui/Cargo.toml
version="$(sed -n 's/^version = "\([^"]*\)".*/\1/p' "$manifest" | head -n 1)"
export CARGO_PROFILE_RELEASE_STRIP=symbols
# The release profile enables thin LTO for the app; the host opts out because
# linux-arm64 is built under qemu and LTO there is prohibitively slow.
export CARGO_PROFILE_RELEASE_LTO=false
export CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16
# Same minimum as the app (Info.plist LSMinimumSystemVersion, package-macos.sh).
if [ "$os" = darwin ]; then export MACOSX_DEPLOYMENT_TARGET=12.3; fi
cargo build --locked --release --manifest-path "$manifest" -p native-code-host --target "$triple"
target="${CARGO_TARGET_DIR:-crates/native-code-gpui/target}"

stage="$(mktemp -d)"
trap 'rm -rf "$stage"' EXIT
install -m 755 "$target/$triple/release/native-code-host" "$stage/native-code-host"
install -m 644 LICENSE NOTICE docs/licenses/LICENSE-CUA-DRIVER-MIT "$stage/"
if [ "$os" = darwin ]; then
  codesign --force --sign "${NATIVE_CODE_CODESIGN_IDENTITY:--}" \
    --identifier ai.esagra.native-code-host "$stage/native-code-host"
fi
if [ "$arch" = "$native" ]; then
  found="$("$stage/native-code-host" --version)"
  [ "$found" = "$version" ] || { echo "Expected $version, built $found" >&2; exit 1; }
fi

mkdir -p "$out"
name="native-code-host-$os-$arch.tar.gz"
COPYFILE_DISABLE=1 tar -czf "$out/$name" -C "$stage" native-code-host LICENSE NOTICE LICENSE-CUA-DRIVER-MIT
if command -v sha256sum >/dev/null 2>&1; then sum=sha256sum; else sum='shasum -a 256'; fi
(cd "$out" && $sum "$name" > "$name.sha256")
cat "$out/$name.sha256"
