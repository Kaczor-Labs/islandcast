use std::ptr;

use serde_json::{Value, json};

use super::ic_native_update;
use crate::{IcBuf, OK, ic_buf_free, ic_core_close, ic_core_open};

#[test]
fn native_shell_routes_rules_through_the_c_abi() {
    // SAFETY: Each handle and buffer is used serially and freed once. All
    // pointers refer to disjoint, initialized storage for their stated ranges.
    unsafe {
        let mut core = ptr::null_mut();
        assert_eq!(ic_core_open(ptr::null(), 0, &mut core), OK);
        let update = |mut request: Value| {
            request["version"] = json!(super::SCHEMA_VERSION);
            let input = request.to_string();
            let mut out = IcBuf::default();
            assert_eq!(
                ic_native_update(
                    core,
                    input.as_ptr(),
                    u32::try_from(input.len()).unwrap(),
                    &mut out
                ),
                OK
            );
            let result: Value =
                serde_json::from_slice(std::slice::from_raw_parts(out.data, out.len as usize))
                    .unwrap();
            assert_eq!(ic_buf_free(out), OK);
            result
        };
        let event = |name, now| {
            update(json!({
                "kind": "clipboard", "event": name, "now_ms": now, "idle_ms": 31_000
            }))
        };
        assert!(event("enable", 0)["action"].is_null());
        assert_eq!(event("session_wake", 1)["action"], "baseline");
        let rest = event("tick", 30_001);
        assert_eq!(
            rest,
            json!({ "action": "rest", "interval_ms": 500, "tolerance_ms": 100 })
        );
        assert!(event("input_monitors_unavailable", 30_001)["action"].is_null());
        assert_eq!(event("tick", 30_501)["action"], "rest");
        assert_eq!(event("session_resigned", 30_502)["action"], "suspend");
        assert!(event("tick", 31_000)["action"].is_null());

        let frame =
            r#"{"v":1,"event":{"kind":"notice","id":"fixture","title":"Done","ttl_secs":1}}"#;
        let push = update(json!({ "kind": "push", "frame": frame, "now_ms": 1 }));
        assert_eq!(push["badge"], "Done");
        assert_eq!(push["expiry_ms"], 1001);
        assert_eq!(
            update(json!({ "kind": "push", "now_ms": 1001 }))["entries"],
            json!([])
        );
        assert!(
            update(json!({ "kind": "push", "frame": "{}", "now_ms": 1001 }))["error"].is_string()
        );

        let bundle = |path, id| json!({ "path": path, "bundle_id": id, "names": ["Editor"], "alternate_names": [] });
        update(
            json!({ "kind": "launcher", "now": 0, "event": "catalogue", "reset": true, "complete": true,
            "bundles": [bundle("/Applications/Editor.app", "example.one"), bundle("/Example/Editor.app", "example.two")] }),
        );
        let search = |query| {
            update(json!({ "kind": "launcher", "now": 0, "event": "query", "query": query }))
        };
        let results = search("Editor");
        let paths: Vec<_> = results["rows"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|row| row["path"].as_str())
            .collect();
        assert!(paths.contains(&"/Applications/Editor.app"));
        assert!(paths.contains(&"/Example/Editor.app"));
        let chord = json!({ "key_code": 13, "modifiers": {
            "command": true, "option": false, "control": false, "shift": false, "function": false
        } });
        let shortcut = update(json!({
            "kind": "shortcut", "proposed": chord, "settings": { "hotkey.app": { "example.one": chord } }
        }));
        assert_eq!(shortcut["collision"], true);
        assert_ne!(shortcut["chord"], chord);

        let settings = update(json!({ "kind": "settings_search", "query": "show animations" }));
        assert_eq!(settings[0]["target"], "Show animations");
        assert_eq!(ic_core_close(core), OK);
    }
}

#[test]
fn native_shell_rejects_missing_and_unsupported_schema_versions() {
    // SAFETY: Each handle and buffer is used serially and freed once. All
    // pointers refer to disjoint, initialized storage for their stated ranges.
    unsafe {
        let mut core = ptr::null_mut();
        assert_eq!(ic_core_open(ptr::null(), 0, &mut core), OK);
        let invoke = |request: &str| {
            let mut out = IcBuf::default();
            let status = ic_native_update(
                core,
                request.as_ptr(),
                u32::try_from(request.len()).unwrap(),
                &mut out,
            );
            let has_output = !out.data.is_null() && out.len > 0;
            assert_eq!(ic_buf_free(out), OK);
            (status, has_output)
        };
        let missing = invoke(r#"{"kind":"clipboard_preference"}"#);
        let future = invoke(r#"{"version":2,"kind":"clipboard_preference"}"#);
        let malformed = invoke(r#"{"version":"1","kind":"clipboard_preference"}"#);
        let current = invoke(r#"{"version":1,"kind":"clipboard_preference"}"#);
        let not_objects = ["[2]", "[1]", " [2]", "2", "null", "\"x\""].map(invoke);
        assert_eq!(ic_core_close(core), OK);
        assert_eq!(not_objects, [(crate::INVALID_ENVELOPE, false); 6]);
        assert_eq!(missing, (crate::INVALID_ENVELOPE, false));
        assert_eq!(future, (crate::UNSUPPORTED_VERSION, false));
        assert_eq!(malformed, (crate::INVALID_ENVELOPE, false));
        assert_eq!(current, (OK, true));
    }
}

#[test]
fn clipboard_preference_reads_the_clipboard_folder_and_fails_closed() {
    let enabled = |data: &std::path::Path| {
        let path = data.as_os_str().as_encoded_bytes();
        let input = br#"{"version":1,"kind":"clipboard_preference"}"#;
        // SAFETY: The handle and buffer are used serially and freed once. All
        // pointers refer to disjoint, initialized storage for their stated ranges.
        unsafe {
            let mut core = ptr::null_mut();
            assert_eq!(
                ic_core_open(path.as_ptr(), u32::try_from(path.len()).unwrap(), &mut core),
                OK
            );
            let mut out = IcBuf::default();
            assert_eq!(
                ic_native_update(core, input.as_ptr(), input.len() as u32, &mut out),
                OK
            );
            let result: Value =
                serde_json::from_slice(std::slice::from_raw_parts(out.data, out.len as usize))
                    .unwrap();
            assert_eq!(ic_buf_free(out), OK);
            assert_eq!(ic_core_close(core), OK);
            result
        }
    };
    let empty = tempfile::tempdir().unwrap();
    assert_eq!(enabled(empty.path()), true);

    let disabled = tempfile::tempdir().unwrap();
    let folder = core_rules::clipboard::folder(disabled.path());
    let mut history = core_rules::clipboard::History::open(&folder, 0).unwrap();
    let settings = core_rules::clipboard::Settings {
        history_enabled: false,
        ..history.settings().clone()
    };
    history.set_settings(settings, 0).unwrap();
    drop(history);
    assert_eq!(enabled(disabled.path()), false);

    let corrupt = tempfile::tempdir().unwrap();
    let folder = core_rules::clipboard::folder(corrupt.path());
    std::fs::create_dir(&folder).unwrap();
    std::fs::write(folder.join("clipboard.sqlite3"), b"unreadable").unwrap();
    assert_eq!(enabled(corrupt.path()), false);
}
