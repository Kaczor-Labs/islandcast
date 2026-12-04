#!/usr/bin/env bash
set -euo pipefail

archive=${1:-target/debug/libislandcast_core.a}
if [[ ${archive##*/} != libislandcast_core.a || ! -f $archive ]]; then
    echo "Expected a static archive named libislandcast_core.a: $archive" >&2
    exit 1
fi

expected=$(cat <<'SYMBOLS'
ic_abi_version
ic_buf_free
ic_call
ic_capture_crop
ic_capture_edit
ic_capture_recording_info
ic_capture_settings
ic_capture_store
ic_capture_text
ic_chord_decide
ic_core_close
ic_core_open
ic_drain
ic_gesture_decide
ic_native_update
ic_pill_frame
ic_push_frame
ic_worker_close
ic_worker_index_commit
ic_worker_index_crawl
ic_worker_open
ic_worker_publish
ic_worker_publish_file
ic_worker_read
ic_worker_run
ic_worker_run_media
ic_worker_send
SYMBOLS
)
if [[ $(uname -s) == Darwin ]]; then
    # Inspect the native archive members without reading Rust's embedded bitcode.
    nm_flags=(--no-llvm-bc -gU)
    macho=1
    expected=$(printf '%s\n' "$expected"         ic_dictation_begin ic_dictation_cancel ic_dictation_deliver ic_dictation_finish ic_dictation_pcm         ic_speech_close ic_speech_download ic_speech_listen ic_speech_open ic_speech_rotate_token |
        LC_ALL=C sort)
else
    nm_flags=(--defined-only --extern-only)
    macho=0
fi

cd "$(dirname "$archive")"
facade_symbols() {
    nm -A -P "${nm_flags[@]}" "$@" libislandcast_core.a |
        awk '$1 ~ /(\[|\(|:)(lib)?islandcast_core[.-][[:alnum:]_.-]+[.]rcgu[.]o(\]|\))?:$/' |
        LC_ALL=C sort
}

# Linker names that survive demangling are the unmangled globals in these members.
raw=$(facade_symbols)
demangled=$(facade_symbols --demangle)
actual=$(LC_ALL=C comm -12 <(printf '%s\n' "$raw") <(printf '%s\n' "$demangled") |
    awk -v macho="$macho" '
        NF < 4 { next }
        !macho && ($2 == "DW.ref.rust_eh_personality" ||
                   $2 == "__rustc_debug_gdb_scripts_section__") {
            if (!reported[$2]++)
                printf "Ignoring rustc ELF metadata %s (nm type %s)\n", $2, $3 > "/dev/stderr"
            next
        }
        { if (macho) sub(/^_/, "", $2); print $2 }
    ' | LC_ALL=C sort -u)
diff -u <(printf '%s\n' "$expected") <(printf '%s\n' "$actual")
printf 'Archive exports match the C ABI\n'
