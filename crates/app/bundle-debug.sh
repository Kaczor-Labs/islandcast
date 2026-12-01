#!/bin/sh
set -eu

if [ "$#" -ne 2 ] || [ ! -x "$1" ]; then
    echo "Usage: $0 <debug executable> <output .app>" >&2
    exit 2
fi
case "$2" in
    *.app) bundle="$2" ;;
    *) echo "The output path must end in .app." >&2; exit 2 ;;
esac
if [ -e "$bundle" ]; then
    echo "The output bundle already exists." >&2
    exit 2
fi

mkdir -p "$bundle/Contents/MacOS"
cp "$1" "$bundle/Contents/MacOS/islandcast"
cat > "$bundle/Contents/Info.plist" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleExecutable</key>
    <string>islandcast</string>
    <key>CFBundleIdentifier</key>
    <string>com.kaczor-labs.islandcast</string>
    <key>CFBundleName</key>
    <string>Islandcast</string>
    <key>CFBundlePackageType</key>
    <string>APPL</string>
    <key>LSMinimumSystemVersion</key>
    <string>14.0</string>
    <key>LSUIElement</key>
    <true/>
    <key>NSMicrophoneUsageDescription</key>
    <string>Include microphone audio in screen recordings when you turn it on.</string>
    <key>NSAppleEventsUsageDescription</key>
    <string>Islandcast reads your Finder selection for AirDrop or Taildrop and the active browser link for Shorten Link. It also uses Automation for system actions and to resume Spotify when you enable play-key resume.</string>
    <key>NSBluetoothAlwaysUsageDescription</key>
    <string>Islandcast uses Bluetooth access only when you run the Toggle Bluetooth action.</string>
</dict>
</plist>
PLIST
codesign --force --sign - "$bundle"
