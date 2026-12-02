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
        assert_eq!(version.assume_init(), 1);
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
        let path = b"/data\0";
        assert_eq!(
            ic_core_open(path.as_ptr(), path.len() as u32, &mut core),
            INVALID_ARGUMENT
        );
    }
}
