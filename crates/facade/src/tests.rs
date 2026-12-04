use std::mem::MaybeUninit;
use std::os::unix::ffi::OsStrExt;
use std::{ffi::OsStr, ptr, slice};

use core_rules::{clipboard::History, downloads_extras::Store};
use serde_json::{Value, json};

use super::decision::{ic_chord_decide, ic_gesture_decide};
use super::*;

const REQUEST: &[u8] = br#"{"version":1,"request_id":7,"generation_id":4,"kind":"store_health"}"#;

#[test]
fn panic_poisons_handle() {
    // SAFETY: Each output points to writable storage and the handle is closed once.
    unsafe {
        let mut core = ptr::null_mut();
        assert_eq!(ic_core_open(ptr::null(), 0, &mut core), OK);
        (*core).panic_next = true;
        let mut wake = 0;
        assert_eq!(ic_call(core, ptr::null(), 0, &mut wake), PANIC);
        let mut out = IcBuf::default();
        let drained = ic_drain(core, &mut out);
        let chord = ic_chord_decide(core, 0, 0, &mut wake);
        let gesture = ic_gesture_decide(core, 0, 0., 0., 0, 0., &mut wake);
        let second_call = ic_call(core, REQUEST.as_ptr(), REQUEST.len() as u32, &mut wake);
        assert_eq!(ic_core_close(core), OK);
        assert_eq!(drained, POISONED);
        assert!(out.data.is_null());
        assert_eq!(chord, POISONED);
        assert_eq!(gesture, POISONED);
        assert_eq!(second_call, POISONED);
    }
}

#[test]
fn abi_round_trip_with_filesystem_bytes_and_uninitialized_outputs() {
    let temp = tempfile::tempdir().unwrap();
    // Darwin's filesystem rejects non-UTF-8 names before SQLite sees the path.
    let directory: &[u8] = if cfg!(target_os = "linux") {
        b"data\xff"
    } else {
        b"data"
    };
    let path = temp.path().join(OsStr::from_bytes(directory));
    History::open(&path.join("Clipboard"), 0).unwrap();
    Store::open(&path).unwrap();

    // SAFETY: The exports initialize their outputs on success and all inputs are live.
    unsafe {
        let mut version = MaybeUninit::uninit();
        assert_eq!(ic_abi_version(version.as_mut_ptr()), OK);
        assert_eq!(version.assume_init(), 14);
        let mut core = MaybeUninit::uninit();
        let bytes = path.as_os_str().as_bytes();
        assert_eq!(
            ic_core_open(bytes.as_ptr(), bytes.len() as u32, core.as_mut_ptr()),
            OK
        );
        let core = core.assume_init();
        let mut wake = MaybeUninit::uninit();
        assert_eq!(
            ic_call(
                core,
                REQUEST.as_ptr(),
                REQUEST.len() as u32,
                wake.as_mut_ptr()
            ),
            OK
        );
        assert_eq!(wake.assume_init(), 1);
        let mut out = MaybeUninit::uninit();
        assert_eq!(ic_drain(core, out.as_mut_ptr()), OK);
        let out = out.assume_init();
        let bytes = slice::from_raw_parts(out.data, out.len as usize);
        let reply: Value = serde_json::from_slice(bytes).unwrap();
        assert_eq!(ic_core_close(core), OK);
        assert_eq!(ic_buf_free(out), OK);
        assert_eq!(
            reply,
            json!({"version": 1, "effects": [{
                "revision": 1, "request_id": 7, "generation_id": 4, "kind": "store_health",
                "storage": { "clipboard": "ready", "downloads": "ready", "indexed": true }
            }]}),
        );
    }
}

#[test]
fn scalar_calls_validate_flags_and_run_core_decisions() {
    // SAFETY: All pointers refer to live local storage or a freshly opened handle.
    unsafe {
        let mut core = ptr::null_mut();
        assert_eq!(ic_core_open(ptr::null(), 0, &mut core), OK);
        let mut decision = 0;
        assert_eq!(ic_chord_decide(core, 53, 0, &mut decision), OK);
        assert_eq!(decision, 1);
        assert_eq!(ic_chord_decide(core, 51, 0, &mut decision), OK);
        assert_eq!(decision, 2);
        assert_eq!(
            ic_chord_decide(core, 0, 128, &mut decision),
            INVALID_ARGUMENT
        );
        assert_eq!(
            ic_gesture_decide(core, 1, 0.05, 0.05, 0, 0., &mut decision),
            OK
        );
        assert_eq!(decision, 1);
        assert_eq!(
            ic_gesture_decide(core, 1, 0.05, 0.05, 1, 0.1, &mut decision),
            OK
        );
        assert_eq!(decision, 2);
        assert_eq!(
            ic_gesture_decide(core, 2, 0., 0., 0, 0., &mut decision),
            INVALID_ARGUMENT
        );
        assert_eq!(
            ic_gesture_decide(core, 1, f64::NAN, 0., 0, 0., &mut decision),
            INVALID_ARGUMENT
        );
        assert_eq!(
            ic_gesture_decide(core, 1, 0.05, 0.05, 2, 0.1, &mut decision),
            INVALID_ARGUMENT
        );
        assert_eq!(
            ic_gesture_decide(core, 1, 0.05, 0.05, 1, f64::NAN, &mut decision),
            INVALID_ARGUMENT
        );
        assert_eq!(
            ic_gesture_decide(core, 1, 0.05, 0.05, 0, f64::NAN, &mut decision),
            OK
        );
        assert_eq!(ic_core_close(core), OK);
    }
}

#[test]
fn invalid_pointer_pairs_are_rejected_without_dereferencing() {
    // SAFETY: Null and oversized buffers are documented error inputs.
    unsafe {
        let mut out = IcBuf::default();
        assert_eq!(ic_abi_version(ptr::null_mut()), INVALID_ARGUMENT);
        assert_eq!(ic_core_close(ptr::null_mut()), INVALID_ARGUMENT);
        assert_eq!(ic_drain(ptr::null_mut(), &mut out), INVALID_ARGUMENT);
        assert_eq!(ic_buf_free(out), OK);

        let mut core = ptr::null_mut();
        assert_eq!(ic_core_open(ptr::null(), 1, &mut core), INVALID_ARGUMENT);
        assert!(core.is_null());
        assert_eq!(
            ic_core_open(ptr::null(), MAX_FRAME_BYTES + 1, &mut core),
            FRAME_TOO_LARGE
        );
        for path in [b"/data\0".as_slice(), b"data"] {
            assert_eq!(
                ic_core_open(path.as_ptr(), path.len() as u32, &mut core),
                INVALID_ARGUMENT,
                "path {path:?}"
            );
            assert!(core.is_null());
        }
        let mut byte = 0;
        for (data, len) in [(ptr::null_mut(), 1), (&raw mut byte, 0)] {
            assert_eq!(
                ic_buf_free(IcBuf { data, len }),
                INVALID_ARGUMENT,
                "buffer {data:?} {len}"
            );
        }
    }
}

#[test]
fn header_constants_match_rust_values() {
    use std::collections::BTreeMap;

    use core_rules::worker::{Kind, Message};

    let header = include_str!("../include/islandcast_core.h");
    let constants: BTreeMap<_, _> = header
        .lines()
        .filter_map(|line| line.strip_prefix("#define IC_"))
        .map(|definition| {
            let (name, value) = definition.split_once(' ').unwrap();
            let value: i64 = value.trim().trim_matches(['(', ')']).parse().unwrap();
            (name, value)
        })
        .collect();
    let expected = BTreeMap::from([
        ("ABI_VERSION", i64::from(ABI_VERSION)),
        ("NATIVE_SCHEMA_VERSION", i64::from(native::SCHEMA_VERSION)),
        ("MAX_FRAME_BYTES", i64::from(MAX_FRAME_BYTES)),
        (
            "MAX_PENDING_EFFECTS",
            i64::try_from(protocol::MAX_EFFECTS).unwrap(),
        ),
        ("OK", i64::from(OK)),
        ("PANIC", i64::from(PANIC)),
        ("POISONED", i64::from(POISONED)),
        ("INVALID_ARGUMENT", i64::from(INVALID_ARGUMENT)),
        ("FRAME_TOO_LARGE", i64::from(FRAME_TOO_LARGE)),
        ("INVALID_UTF8", i64::from(INVALID_UTF8)),
        ("INVALID_ENVELOPE", i64::from(INVALID_ENVELOPE)),
        ("UNSUPPORTED_VERSION", i64::from(UNSUPPORTED_VERSION)),
        ("QUEUE_FULL", i64::from(QUEUE_FULL)),
        ("INTERNAL", i64::from(INTERNAL)),
        ("SPEECH_BUSY", -14),
        ("DICTATION_PASTE", 1),
        ("DICTATION_COPY", 2),
        ("DICTATION_PASTE_AND_COPY", 3),
        ("WORKER_CLOSED", i64::from(worker::CLOSED)),
        ("WORKER_ACCESS_DENIED", i64::from(worker::ACCESS_DENIED)),
        ("WORKER_CANCELLED", i64::from(worker::CANCELLED)),
        (
            "WORKER_ARCHIVE_CANCEL_SECONDS",
            i64::from(worker::ARCHIVE_CANCEL_SECONDS),
        ),
        (
            "WORKER_DESTINATION_EXISTS",
            i64::from(worker::DESTINATION_EXISTS),
        ),
        ("WORKER_INDEX", i64::from(Kind::Index as u8)),
        ("WORKER_SPEECH", i64::from(Kind::Speech as u8)),
        ("WORKER_WEB", i64::from(Kind::Web as u8)),
        ("WORKER_MEDIA", i64::from(Kind::Media as u8)),
        ("WORKER_TOOLS", i64::from(Kind::Tools as u8)),
        ("WORKER_HELLO", i64::from(Message::Hello as u8)),
        ("WORKER_PROGRESS", i64::from(Message::Progress as u8)),
        ("WORKER_QUESTION", i64::from(Message::Question as u8)),
        ("WORKER_ANSWER", i64::from(Message::Answer as u8)),
        ("WORKER_CANCEL", i64::from(Message::Cancel as u8)),
        ("WORKER_DONE", i64::from(Message::Done as u8)),
        ("WORKER_ERROR", i64::from(Message::Error as u8)),
        ("MOD_COMMAND", i64::from(decision::COMMAND)),
        ("MOD_OPTION", i64::from(decision::OPTION)),
        ("MOD_CONTROL", i64::from(decision::CONTROL)),
        ("MOD_SHIFT", i64::from(decision::SHIFT)),
        ("MOD_FUNCTION", i64::from(decision::FUNCTION)),
        ("CHORD_IGNORE", i64::from(decision::CHORD_IGNORE)),
        ("CHORD_CANCEL", i64::from(decision::CHORD_CANCEL)),
        ("CHORD_CLEAR", i64::from(decision::CHORD_CLEAR)),
        ("CHORD_BIND", i64::from(decision::CHORD_BIND)),
        ("GESTURE_PLAIN", i64::from(decision::GESTURE_PLAIN)),
        ("GESTURE_MIDDLE", i64::from(decision::GESTURE_MIDDLE)),
        ("GESTURE_BOUNCE", i64::from(decision::GESTURE_BOUNCE)),
    ]);
    assert_eq!(constants, expected);
}
