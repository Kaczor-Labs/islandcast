#!/bin/bash
# Dev-only: build Islandcast with InjectionLite hot reload and run it in this terminal.
# Saving a Swift file under native/ recompiles it and rebinds it in the running app.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
native=$(dirname "$here")
dir=${HOT_RELOAD_DIR:-${TMPDIR:-/tmp}/islandcast-hot-reload}

swift build -c debug --only-use-versions-from-resolved-file --package-path "$here" --scratch-path "$dir/swiftpm"
xcodebuild -project "$native/Islandcast.xcodeproj" -scheme Islandcast -configuration Debug \
  -destination "platform=macOS,arch=$(uname -m)" ONLY_ACTIVE_ARCH=YES \
  -xcconfig "$here/HotReload.xcconfig" -derivedDataPath "$dir/build" build

log=
for candidate in "$dir"/build/Logs/Build/*.xcactivitylog; do
  if [[ -f $candidate && ( -z $log || $candidate -nt $log ) ]]; then log=$candidate; fi
done
if [[ ! -s $log ]]; then
  echo "run.sh: no build log in $dir/build/Logs/Build" >&2
  exit 1
fi

fifo="$dir/run-$$.fifo"
warmup="$dir/build/.hot-reload-warmup"
script_pid=
trap 'rm -f "$fifo" "$warmup"' EXIT
mkfifo "$fifo"

# script gives the app a terminal, so its log lines arrive as they are printed. It starts the app
# in a session of its own, so a signal to this script reaches the app only through stop.
# dyld drops DYLD_ variables when it starts a system binary such as script, so env sets it after.
script -q /dev/null /usr/bin/env DYLD_INSERT_LIBRARIES="$dir/swiftpm/debug/libHotReload.dylib" \
  INJECTION_DIRECTORIES="$native,$dir/build" \
  "$dir/build/Build/Products/Debug/Islandcast.app/Contents/MacOS/islandcast" \
  -HotReloadingBuildLogsDir "$log" < /dev/null > "$fifo" 2>&1 &
script_pid=$!

# Ctrl-C, SIGTERM and SIGHUP end a session normally: stop the app and exit 0.
# shellcheck disable=SC2329 # the trap below calls it
stop() {
  trap - INT TERM HUP
  pkill -TERM -P "$script_pid" 2>/dev/null || true
  kill -TERM "$script_pid" 2>/dev/null || true
  wait "$script_pid" 2>/dev/null || true
  exit 0
}
trap stop INT TERM HUP

# InjectionLite spends the first batch of file events after launch on finding the build log, so
# the script writes one into the watched build folder. Saves before the ready line are lost.
ready=
while IFS= read -r line; do
  printf '%s\n' "$line"
  if [[ $line == *"Watching for source changes"* ]]; then printf 'warm\n' > "$warmup"; fi
  if [[ -z $ready && $line == *"Setting derivedLog"* ]]; then
    ready=1
    echo "run.sh: hot reload ready"
  fi
done < "$fifo"

status=0
wait "$script_pid" || status=$?
# script reports the app's end by signal as the signal number.
case $status in 0|2|15|130|143) exit 0 ;; *) exit "$status" ;; esac
