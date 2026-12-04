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
cp "$(dirname "$0")/Info.plist" "$bundle/Contents/Info.plist"
# Hardened Runtime stops other processes injecting libraries into the app that holds
# the privacy permissions. ISLANDCAST_SIGN_IDENTITY picks a certificate; the default
# is an ad-hoc signature.
codesign --force --options runtime \
    --entitlements "$(dirname "$0")/entitlements.plist" \
    --sign "${ISLANDCAST_SIGN_IDENTITY:--}" "$bundle"
