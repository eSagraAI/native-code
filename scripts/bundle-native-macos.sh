#!/usr/bin/env bash
# Package an already-built native executable; do not build or launch the app.
# Development bundles use separate data; release bundles use installed app data.
set -euo pipefail
cd "$(dirname "$0")/.."
if [ "$(uname -s)" != Darwin ]; then
  echo 'macOS app bundles must be packaged on macOS.' >&2
  exit 1
fi

native_profile="${1:-release}"
native_target="${2:-${CARGO_TARGET_DIR:-crates/native-code-gpui/target}}/$native_profile"
native_version="${3:-$(sed -n 's/^version = "\([^"]*\)".*/\1/p' crates/native-code-gpui/Cargo.toml)}"
if [ "$native_profile" = release ]; then
  native_data_mode="${4:-native-code-data}"
else
  native_data_mode="${4:-dev-data}"
fi
case "$native_data_mode" in
  dev-data|native-code-data) ;;
  *) echo "Unknown data mode: $native_data_mode" >&2; exit 1 ;;
esac
native_bundle="$native_target/Native Code.app"
native_binary="$native_target/native-code"
if [ ! -f "$native_binary" ]; then
  echo "Missing native executable: $native_binary" >&2
  echo 'Build it with cargo first, or use npm run build.' >&2
  exit 1
fi

mkdir -p "$native_bundle/Contents/MacOS" "$native_bundle/Contents/Resources"
# Replace the inode atomically so macOS does not reuse an older signature cache.
cp "$native_binary" "$native_bundle/Contents/MacOS/native-code.next"
mv -f "$native_bundle/Contents/MacOS/native-code.next" "$native_bundle/Contents/MacOS/native-code"
cp assets/branding/icon.icns "$native_bundle/Contents/Resources/native-code.icns"
# Ship the app's attribution and the license texts for GPUI and embedded assets.
# Add these before signing so the signature covers the notices too.
native_licenses="$native_bundle/Contents/Resources/licenses"
mkdir -p "$native_licenses"
cp LICENSE NOTICE docs/licenses/LICENSE-BOTIJO-MIT docs/licenses/LICENSE-CUA-DRIVER-MIT \
  docs/licenses/LICENSE-GPUI-APACHE docs/licenses/LICENSE-MERMAID-MIT \
  docs/licenses/LICENSE-TINYASR-APACHE docs/licenses/LICENSE-SILERO-VAD-MIT "$native_licenses/"
native_assets=crates/native-code-gpui/assets
cp "$native_assets/hugeicons.LICENSE" "$native_assets/dark-plus.LICENSE" \
  "$native_assets/native-editor.LICENSE.txt" "$native_licenses/"
cp "$native_assets/material/LICENSE" "$native_licenses/material-icons.LICENSE"
# Launch the binary itself: an exec'ing launcher changes the pid version, and macOS
# then refuses the menu bar item. The app reads NativeCodeDataMode from Info.plist.
native_executable="native-code"
native_short_version="${native_version%%-*}"
native_build_version="$native_short_version"
if [[ "$native_version" == *-preview.* ]]; then
  native_build_version="${native_version##*-preview.}"
fi
cat > "$native_bundle/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleExecutable</key><string>$native_executable</string>
<key>NativeCodeDataMode</key><string>$native_data_mode</string>
<key>CFBundleIdentifier</key><string>ai.esagra.nativecode</string>
<key>CFBundleName</key><string>Native Code</string>
<key>CFBundleDisplayName</key><string>Native Code</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleShortVersionString</key><string>$native_short_version</string>
<key>CFBundleVersion</key><string>$native_build_version</string>
<key>NativeCodeVersion</key><string>$native_version</string>
<key>CFBundleIconFile</key><string>native-code.icns</string>
<key>LSApplicationCategoryType</key><string>public.app-category.developer-tools</string>
<key>LSMinimumSystemVersion</key><string>12.3</string>
<key>NSAppleEventsUsageDescription</key><string>A command run by an agent or a terminal in Native Code wants to control another app.</string>
<key>NSMicrophoneUsageDescription</key><string>Native Code records from the microphone only while you dictate, and transcribes on this Mac.</string>
<key>NSPrincipalClass</key><string>NSApplication</string>
<key>NSHighResolutionCapable</key><true/>
</dict></plist>
PLIST
native_identity="${NATIVE_CODE_SIGNING_IDENTITY:--}"
if [ "$native_identity" = - ]; then
  codesign --force --sign - "$native_bundle"
else
  codesign --force --sign "$native_identity" --options runtime --timestamp \
    --entitlements assets/branding/Entitlements.plist "$native_bundle"
fi
printf 'App: %s\n' "$native_bundle"
