#!/bin/sh
# Adds this unpacked copy of Native Code to the applications menu of the current
# user. Run it again after moving the folder; --remove takes the entry away.
set -eu
here="$(cd "$(dirname "$0")" && pwd)"
data="${XDG_DATA_HOME:-$HOME/.local/share}"
entry="$data/applications/ai.esagra.nativecode.desktop"
icons="$data/icons/hicolor"

if [ "${1:-}" = --remove ]; then
  rm -f "$entry" "$icons"/*/apps/native-code.png "$icons/scalable/apps/native-code.svg"
  exit 0
fi

mkdir -p "$data/applications" "$icons"
cp -R "$here/share/icons/hicolor/." "$icons/"
# Inside the quotes of Exec the spec escapes \ " ` and $, and % is written twice.
exec="$(printf %s "$here/native-code" | sed -e 's/[\\"`$]/\\\\&/g' -e 's/%/%%/g')"
cat > "$entry" <<DESKTOP
[Desktop Entry]
Type=Application
Name=Native Code
Comment=Native workspace for coding agents
Exec="$exec"
Icon=native-code
Categories=Development;IDE;
Keywords=agent;code;chat;editor;terminal;
Terminal=false
StartupNotify=true
StartupWMClass=ai.esagra.nativecode
DESKTOP
echo "Native Code is in your applications menu."
