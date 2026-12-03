#!/bin/bash
# Dev-only: build Islandcast with InjectionLite hot reload and run it in this terminal.
# Saving a Swift file under native/ recompiles it and rebinds it in the running app.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
native=$(dirname "$here")
dir=${HOT_RELOAD_DIR:-${TMPDIR:-/tmp}/islandcast-hot-reload}

swift build -c debug --package-path "$here" --scratch-path "$dir/swiftpm"
xcodebuild -project "$native/Islandcast.xcodeproj" -scheme Islandcast -configuration Debug \
  -destination "platform=macOS,arch=$(uname -m)" ONLY_ACTIVE_ARCH=YES \
  -xcconfig "$here/HotReload.xcconfig" -derivedDataPath "$dir/build" build

log=$(ls -t "$dir"/build/Logs/Build/*.xcactivitylog | head -n 1)
export INJECTION_DIRECTORIES="$native,$dir/build"

# script gives the app a terminal, so its log lines arrive as they are printed.
# dyld drops DYLD_ variables when it starts a system binary such as script, so env sets it after.
# InjectionLite spends the first file write after launch on finding the build log, so the script writes one.
set +e
script -q /dev/null /usr/bin/env DYLD_INSERT_LIBRARIES="$dir/swiftpm/debug/libHotReload.dylib" \
  "$dir/build/Build/Products/Debug/Islandcast.app/Contents/MacOS/islandcast" \
  -HotReloadingBuildLogsDir "$log" | while IFS= read -r line; do
  printf '%s\n' "$line"
  [[ $line == *"Watching for source changes"* ]] && printf '*\n' > "$here/exports.txt"
done
status=${PIPESTATUS[0]}
# Quitting the app with Ctrl-C or SIGTERM ends a session normally. script reports the signal number.
case $status in 0|2|15|130|143) exit 0 ;; *) exit "$status" ;; esac
