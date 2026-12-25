#!/bin/sh
# Hands the shared screen to another Bot: closes every app the previous Bot
# opened through the driver (they carry NC_SCREEN=1). Commands other Bots run in
# parallel with desktop_exec do not carry the mark and are left alone.
set -u
marked() {
  for dir in /proc/[0-9]*; do
    pid="${dir#/proc/}"
    [ "$pid" = "$$" ] && continue
    if { tr '\0' '\n' < "$dir/environ"; } 2>/dev/null | grep -qx 'NC_SCREEN=1'; then
      echo "$pid"
    fi
  done
}
pids="$(marked)"
[ -z "$pids" ] && exit 0
kill $pids 2>/dev/null
for _ in 1 2 3 4 5 6 7 8 9 10; do
  pids="$(marked)"
  [ -z "$pids" ] && exit 0
  sleep 0.2
done
kill -9 $pids 2>/dev/null
exit 0
