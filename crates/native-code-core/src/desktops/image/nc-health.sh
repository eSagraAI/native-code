#!/bin/sh
# Healthy means a Bot can work: the X display answers and the viewer is served.
# The container drops every capability but SETUID/SETGID, so root cannot read the
# desktop user's X authority file: the display check runs as that user.
set -eu
setpriv --reuid cua --regid cua --clear-groups \
  env DISPLAY=:1 XAUTHORITY=/home/cua/.Xauthority xset q >/dev/null 2>&1
curl --fail --silent --max-time 3 "http://127.0.0.1:${NOVNC_PORT:-6901}/vnc.html" >/dev/null
