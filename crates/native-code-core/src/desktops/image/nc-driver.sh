#!/bin/sh
# Entry point of `docker exec -i`: one private Cua Driver session over stdio.
# $1 is the Bot home; every app the driver opens inherits it, so Bots that share
# a desktop never share browser profiles. $2 is the working directory.
#
# The runtime is a separate daemon on purpose. Apps inherit the standard output
# of the process that opens them; with `mcp --direct` that is the JSON-RPC
# stream, which an app could corrupt or forge. Here they write to a log file.
set -eu
HOME="${1:?bot home}"
export HOME
export DISPLAY=:1 XAUTHORITY=/home/cua/.Xauthority XDG_SESSION_TYPE=x11
export XDG_RUNTIME_DIR=/run/user/1000 DBUS_SESSION_BUS_ADDRESS=unix:path=/run/user/1000/bus
export GNOME_ACCESSIBILITY=1 NO_AT_BRIDGE=0 NC_SCREEN=1
export CUA_DRIVER_RS_TELEMETRY_ENABLED=false CUA_DRIVER_RS_UPDATE_CHECK=false
export CUA_DRIVER_DISABLE_RUN_SCRIPT=1 NO_COLOR=1
mkdir -p "$HOME"
cd "${2:-$HOME}"

driver=/opt/native-code/cua-driver
run="$XDG_RUNTIME_DIR/nc-driver-$$"
"$driver" serve --socket "$run.sock" --pid-file "$run.pid" --permission-mode standard \
  --cursor-reduced-motion on </dev/null >"$run.log" 2>&1 &
daemon=$!
finish() {
  kill "$daemon" 2>/dev/null || true
  rm -f "$run.sock" "$run.pid" "$run.log"
}
trap finish EXIT
trap 'exit 143' HUP INT TERM

tries=0
until [ -S "$run.sock" ]; do
  tries=$((tries + 1))
  if [ "$tries" -gt 100 ] || ! kill -0 "$daemon" 2>/dev/null; then
    tail -n 20 "$run.log" >&2 || true
    echo "Cua Driver did not start inside the desktop" >&2
    exit 1
  fi
  sleep 0.1
done
# Since 0.82.0 the default MCP surface only lists the packed tools. Native
# Code maps its curated computer_* tools onto the individual ones, so the
# bridge asks for the full registry explicitly (no-op for older drivers).
# No exec: the EXIT trap must stay alive to stop the per-session daemon.
if "$driver" mcp --help 2>/dev/null | grep -q -- '--legacy-mcp'; then
  "$driver" mcp --socket "$run.sock" --legacy-mcp
else
  "$driver" mcp --socket "$run.sock"
fi
