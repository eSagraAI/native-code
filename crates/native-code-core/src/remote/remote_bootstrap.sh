set -eu
umask 077
BASE="$HOME/.native-code-host"
ENTRY="$BASE/bin/native-code-host"
VERSION=@@VERSION@@
RELEASE=@@RELEASE@@
PACKAGE_SHA256=@@PACKAGE_SHA256@@
FORCE_UPGRADE=${NATIVE_CODE_HOST_FORCE_UPGRADE:-0}
HOST_PORT=${NATIVE_CODE_HOST_PORT:-3774}
fail() { echo "$1" >&2; exit 1; }

package() {
  : @@PACKAGE@@
}

if [ ! -x "$ENTRY" ] || [ "$FORCE_UPGRADE" = 1 ]; then
  case "$(uname -s)" in Darwin) OS=darwin ;; Linux) OS=linux ;; *) fail 'Native Code Host supports macOS and Linux.' ;; esac
  case "$(uname -m)" in arm64|aarch64) ARCH=arm64 ;; x86_64|amd64) ARCH=x64 ;; *) fail 'Unsupported host architecture.' ;; esac
  FILE="native-code-host-$OS-$ARCH.tar.gz"
  mkdir -p "$BASE/runtime" "$BASE/bin"
  chmod 700 "$BASE"
  TMP=$(mktemp -d "$BASE/runtime/.install.XXXXXXXX")
  trap 'rm -rf "$TMP"' EXIT
  trap 'exit 130' HUP INT TERM
  download() {
    if command -v curl >/dev/null 2>&1; then
      curl --proto '=https' --proto-redir '=https' -fLsS --connect-timeout 15 --max-time 180 "$1" -o "$2"
    elif command -v wget >/dev/null 2>&1; then
      wget --https-only --timeout=180 -q -O "$2" "$1"
    else
      fail 'Install curl or wget on this machine and try again.'
    fi
  }
  if [ -n "$PACKAGE_SHA256" ]; then
    package > "$TMP/$FILE"
    EXPECTED=$PACKAGE_SHA256
  else
    if ! download "$RELEASE/$FILE" "$TMP/$FILE" || ! download "$RELEASE/$FILE.sha256" "$TMP/checksum"; then
      fail "Could not download $FILE $VERSION. Check that this machine can reach github.com and that this Native Code release includes host packages."
    fi
    EXPECTED=$(awk 'NR == 1 {print $1}' "$TMP/checksum")
  fi
  case "$EXPECTED" in *[!0-9a-f]*|'') fail 'Invalid host package checksum.' ;; esac
  [ "${#EXPECTED}" -eq 64 ] || fail 'Invalid host package checksum.'
  if command -v shasum >/dev/null 2>&1; then
    ACTUAL=$(shasum -a 256 "$TMP/$FILE" | awk '{print $1}')
  elif command -v sha256sum >/dev/null 2>&1; then
    ACTUAL=$(sha256sum "$TMP/$FILE" | awk '{print $1}')
  else
    fail 'Install shasum or sha256sum on this machine and try again.'
  fi
  [ "$EXPECTED" = "$ACTUAL" ] || fail 'Native Code Host package checksum mismatch.'
  mkdir "$TMP/unpacked"
  tar -xzf "$TMP/$FILE" -C "$TMP/unpacked"
  FOUND=$("$TMP/unpacked/native-code-host" --version) || fail 'Native Code Host cannot run on this machine.'
  [ "$FOUND" = "$VERSION" ] || fail 'Native Code Host version mismatch.'
  NAME="$VERSION-$OS-$ARCH-${TMP##*.}"
  # A running host keeps its own folder until the service has moved over.
  mv "$TMP/unpacked" "$BASE/runtime/$NAME"
  ln -s "../runtime/$NAME/native-code-host" "$TMP/entry"
  mv -f "$TMP/entry" "$ENTRY"

  # The host this project had before used the same port.
  LEGACY="$HOME/.monocode-host/bin/monocode-host"
  if [ -x "$LEGACY" ]; then "$LEGACY" service uninstall >/dev/null 2>&1 || true; fi

  "$ENTRY" service install --port "$HOST_PORT" >/dev/null
  for OLD in "$BASE/runtime"/*; do
    [ "$OLD" = "$BASE/runtime/$NAME" ] || rm -rf "$OLD"
  done
elif ! "$ENTRY" connection-info >/dev/null 2>&1; then
  "$ENTRY" service install --port "$HOST_PORT" >/dev/null
fi
"$ENTRY" connection-info
