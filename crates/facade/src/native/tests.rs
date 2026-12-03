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
        let future = invoke(r#"{"version":3,"kind":"clipboard_preference"}"#);
        let malformed = invoke(r#"{"version":"1","kind":"clipboard_preference"}"#);
        let current = invoke(
            &json!({"version": super::SCHEMA_VERSION, "kind": "clipboard_preference"}).to_string(),
        );
        let not_objects = ["[2]", "[1]", " [2]", "2", "null", "\"x\""].map(invoke);
        assert_eq!(ic_core_close(core), OK);
        assert_eq!(not_objects, [(crate::INVALID_ENVELOPE, false); 6]);
        assert_eq!(missing, (crate::INVALID_ENVELOPE, false));
        assert_eq!(future, (crate::UNSUPPORTED_VERSION, false));
        assert_eq!(malformed, (crate::INVALID_ENVELOPE, false));
        assert_eq!(current, (OK, true));
    }
}

#[cfg(target_os = "macos")]
#[test]
fn system_script_catalogue_and_plan_are_headless() {
    use std::{
        fs,
        os::unix::{ffi::OsStrExt, fs::PermissionsExt},
    };
    let folder = tempfile::tempdir().unwrap();
    let script = folder.path().join("test-script");
    fs::write(
        &script,
        "#!/bin/sh\n# @islandcast.title Fixture\n# @islandcast.mode compact\nexit 99\n",
    )
    .unwrap();
    fs::set_permissions(&script, fs::Permissions::from_mode(0o700)).unwrap();
    let invalid = folder.path().join("invalid");
    fs::write(&invalid, "#!/bin/sh\n").unwrap();
    fs::set_permissions(&invalid, fs::Permissions::from_mode(0o700)).unwrap();

    // SAFETY: Each handle and buffer is used serially and freed once.
    unsafe {
        let path = folder.path().as_os_str().as_bytes();
        let mut core = ptr::null_mut();
        assert_eq!(
            ic_core_open(path.as_ptr(), path.len().try_into().unwrap(), &mut core),
            OK
        );
        let update = |mut request: Value| {
            request["version"] = json!(super::SCHEMA_VERSION);
            let input = request.to_string();
            let mut out = IcBuf::default();
            assert_eq!(
                ic_native_update(
                    core,
                    input.as_ptr(),
                    input.len().try_into().unwrap(),
                    &mut out
                ),
                OK
            );
            let result = serde_json::from_slice::<Value>(std::slice::from_raw_parts(
                out.data,
                out.len as usize,
            ))
            .unwrap();
            assert_eq!(ic_buf_free(out), OK);
            result
        };
        let result = update(
            json!({"kind":"system", "feature":"script_commands", "event":"scan", "directory":folder.path()}),
        );
        assert_eq!(result["commands"].as_array().unwrap().len(), 1);
        assert_eq!(result["skipped"], 1);
        let result = update(
            json!({"kind":"system", "feature":"script_commands", "event":"prepare", "id":result["commands"][0]["id"], "arguments":{}}),
        );
        assert_eq!(result["program"], json!(script));
        assert_eq!(result["directory"], json!(folder.path()));
        assert_eq!(ic_core_close(core), OK);
    }
}

#[cfg(target_os = "macos")]
#[test]
fn corrupt_system_journal_refuses_a_write_through_the_c_abi() {
    use std::{fs, os::unix::ffi::OsStrExt};

    let folder = tempfile::tempdir().unwrap();
    let journal = folder.path().join(core_rules::mac_tools::JOURNAL_FILE);
    fs::write(&journal, "damaged").unwrap();
    let request = json!({
        "version": super::SCHEMA_VERSION, "kind": "system", "feature": "mac_tools",
        "event": "set", "id": "mac-tools-path-bar", "enabled": true
    })
    .to_string();

    // SAFETY: Each handle and buffer is used serially and freed once.
    unsafe {
        let root = folder.path().as_os_str().as_bytes();
        let mut core = ptr::null_mut();
        let mut result = IcBuf::default();
        assert_eq!(
            ic_core_open(root.as_ptr(), root.len().try_into().unwrap(), &mut core),
            OK
        );
        assert_eq!(
            ic_native_update(
                core,
                request.as_ptr(),
                request.len().try_into().unwrap(),
                &mut result
            ),
            OK
        );
        let bytes = std::slice::from_raw_parts(result.data, result.len as usize);
        let reply: Value = serde_json::from_slice(bytes).unwrap();
        assert_eq!(
            reply["error"],
            core_rules::mac_tools::Error::CorruptJournal.to_string()
        );
        assert_eq!(ic_buf_free(result), OK);
        assert_eq!(ic_core_close(core), OK);
    }

    assert_eq!(fs::read_to_string(journal).unwrap(), "damaged");
}

#[cfg(target_os = "macos")]
pub(super) unsafe fn system_request(
    core: *mut crate::IcCore,
    mut request: Value,
) -> (crate::Status, Value) {
    request["version"] = json!(super::SCHEMA_VERSION);
    request["kind"] = json!("system");
    let input = request.to_string();
    let mut out = IcBuf::default();
    // SAFETY: The caller owns the live handle and both byte buffers outlive the call.
    let status = unsafe {
        ic_native_update(
            core,
            input.as_ptr(),
            input.len().try_into().unwrap(),
            &mut out,
        )
    };
    let reply = if out.data.is_null() {
        Value::Null
    } else {
        // SAFETY: The response points to its initialized bytes until ic_buf_free.
        serde_json::from_slice(unsafe { std::slice::from_raw_parts(out.data, out.len as usize) })
            .unwrap()
    };
    // SAFETY: The buffer is still owned by this test.
    assert_eq!(unsafe { ic_buf_free(out) }, OK);
    (status, reply)
}

#[cfg(target_os = "macos")]
#[test]
fn process_snapshot_refuses_a_stale_generation_through_the_abi() {
    use std::process::{Child, Command, Stdio};

    struct Fixture(Child);
    impl Drop for Fixture {
        fn drop(&mut self) {
            drop(self.0.stdin.take());
            let _ = self.0.wait();
        }
    }

    let mut child = Fixture(
        Command::new("/bin/cat")
            .stdin(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    // SAFETY: This test exclusively owns the handle and closes it on this thread.
    unsafe {
        let mut core = ptr::null_mut();
        assert_eq!(ic_core_open(ptr::null(), 0, &mut core), OK);
        let (status, snapshot) =
            system_request(core, json!({"feature":"processes","event":"snapshot"}));
        assert_eq!(status, OK);
        let pid = child.0.id();
        assert!(
            snapshot["rows"]
                .as_array()
                .unwrap()
                .iter()
                .any(|row| row["pid"] == pid && row["can_signal"] == true)
        );
        let generation = snapshot["generation"].as_u64().unwrap();
        let (status, result) = system_request(
            core,
            json!({
                "feature":"processes","event":"signal","pid":pid,"generation":generation-1,"force":true
            }),
        );
        assert_eq!(ic_core_close(core), OK);
        assert_eq!(status, OK);
        assert!(result["error"].is_string(), "{result}");
        assert!(child.0.try_wait().unwrap().is_none());
    }
}

#[test]
fn clipboard_preference_reads_the_clipboard_folder_and_fails_closed() {
    let enabled = |data: &std::path::Path| {
        let path = data.as_os_str().as_encoded_bytes();
        let input =
            json!({"version": super::SCHEMA_VERSION, "kind": "clipboard_preference"}).to_string();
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
                ic_native_update(
                    core,
                    input.as_ptr(),
                    u32::try_from(input.len()).unwrap(),
                    &mut out,
                ),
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
