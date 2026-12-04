#!/bin/bash
set -euo pipefail
export LC_ALL=C

binary="$1/Contents/MacOS/islandcast"
map_prefix="$2"
archs=$(xcrun lipo -archs "$binary")

for arch in $archs; do
    dependencies=$(xcrun otool -arch "$arch" -L "$binary" | tail -n +2)
    symbols=$(xcrun nm -arch "$arch" --no-llvm-bc -P "$binary")
    map="${map_prefix}-${arch}.txt"
    map_entries=$(sed -E '/^# Path:/d; s@^(\[[[:space:]]*[0-9]+\][[:space:]]+).*/@\1@' "$map")
    if grep -Eiq 'gpui|objc2|/PrivateFrameworks/' <<< "$dependencies" ||
        grep -Eiq 'gpui|islandcast_ui' <<< "$symbols"$'\n'"$map_entries"; then
        echo "$arch: found GPUI or an unexpected dynamic dependency" >&2
        exit 1
    fi
    if awk '
        /^# Object files:/ { objects=1; next }
        /^# / { objects=0 }
        objects && tolower($0) ~ /objc2/ && $0 !~ /libislandcast_core[.]a/ { found=1 }
        END { exit !found }
    ' <<< "$map_entries"; then
        echo "$arch: found objc2 outside the Rust archive" >&2
        exit 1
    fi
    if grep -Eq '^_(CoreDockSendNotification|MTDevice(CreateList|Start|Stop)|MT(Unregister|Register)ContactFrameCallback|DisplayServices[[:alnum:]_]*) U ' <<< "$symbols"; then
        echo "$arch: found a direct import of a runtime-only symbol" >&2
        exit 1
    fi
    if ! grep -Eq 'libislandcast_core[.]a\(islandcast_core[.-][^)]*[.]o\)' "$map"; then
        echo "$arch: link map is missing libislandcast_core.a facade objects" >&2
        exit 1
    fi
    for symbol in ic_abi_version ic_core_open ic_native_update ic_push_frame \
        ic_capture_crop ic_capture_edit ic_capture_recording_info ic_capture_settings \
        ic_worker_close ic_worker_open ic_worker_publish ic_worker_read ic_worker_run ic_worker_send ic_worker_run_media ic_speech_open; do
        if ! grep -Eq "^_${symbol} [Tt] " <<< "$symbols" ||
           ! awk -v sym="_$symbol" '
               /^# Symbols:/ { live = 1 }
               /^# Dead Stripped Symbols:/ { live = 0 }
               live && $NF == sym { found = 1 }
               END { exit !found }
           ' "$map"; then
            echo "$arch: missing live facade symbol $symbol" >&2
            exit 1
        fi
    done
    echo "$arch: Rust facade is linked without GPUI or private runtime imports"
done
