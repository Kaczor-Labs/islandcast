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
        let previous = invoke(r#"{"version":3,"kind":"clipboard_preference"}"#);
        let future = invoke(
            &json!({"version":super::SCHEMA_VERSION + 1,"kind":"clipboard_preference"}).to_string(),
        );
        let malformed = invoke(r#"{"version":"1","kind":"clipboard_preference"}"#);
        let schema =
            json!({"version":super::SCHEMA_VERSION,"kind":"clipboard_preference"}).to_string();
        let current = invoke(&schema);
        let not_objects = ["[2]", "[1]", " [2]", "2", "null", "\"x\""].map(invoke);
        let large_object = format!("{}{}", " ".repeat(crate::MAX_FRAME_BYTES as usize), schema);
        let large_reply = invoke(&large_object);
        assert_eq!(ic_core_close(core), OK);
        assert_eq!(not_objects, [(crate::INVALID_ENVELOPE, false); 6]);
        assert_eq!(missing, (crate::INVALID_ENVELOPE, false));
        assert_eq!(future, (crate::UNSUPPORTED_VERSION, false));
        assert_eq!(malformed, (crate::INVALID_ENVELOPE, false));
        assert_eq!(current, (OK, true));
        assert_eq!(previous, (crate::UNSUPPORTED_VERSION, false));
        assert_eq!(large_reply, (OK, true));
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
        update(json!({
            "kind":"launcher", "event":"script_catalogue", "now":1, "commands":result["commands"]
        }));
        let result = update(
            json!({"kind":"system", "feature":"script_commands", "event":"prepare", "id":result["commands"][0]["id"], "arguments":{}}),
        );
        assert_eq!(result["program"], json!(script));
        assert_eq!(result["directory"], json!(folder.path()));
        let presented = update(json!({
            "kind":"system", "feature":"script_commands", "event":"present",
            "title":"Fixture", "mode":"full_output", "exit":{"code":4},
            "stdout":b"hello", "stderr":b"error", "truncated":true
        }));
        assert_eq!(presented["kind"], "page");
        assert_eq!(
            presented["text"],
            "hello\nerror\n\nOutput cut at 256 KB.\n\nFixture failed (exit 4)"
        );
        let rows = update(json!({"kind":"launcher","event":"query","query":"Fixture","now":1}));
        assert!(rows["rows"].as_array().unwrap().iter().any(|row| {
            row["id"]
                .as_str()
                .is_some_and(|id| id.starts_with("script-command:"))
        }));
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

    let spawn = crate::worker_tests::lock_spawn();
    let mut child = Fixture(
        Command::new("/bin/cat")
            .stdin(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    drop(spawn);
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
fn island_pages_apply_deadlines_and_visibility_through_the_abi() {
    let folder = tempfile::tempdir().unwrap();
    let account = core_rules::ai_usage::Account::new(
        core_rules::ai_usage::Provider::Codex,
        "Fixture",
        "fake-tool",
        "/fixture/profile",
    );
    let account_id = account.id.to_string();
    core_rules::ai_usage::Store::new(folder.path())
        .save_accounts(std::slice::from_ref(&account))
        .unwrap();
    let root = folder.path().as_os_str().as_encoded_bytes();
    // SAFETY: The handle is used serially. The readable root lives through open and
    // disjoint outputs are freed after each call.
    unsafe {
        let mut core = ptr::null_mut();
        assert_eq!(
            ic_core_open(root.as_ptr(), u32::try_from(root.len()).unwrap(), &mut core),
            OK
        );
        let update = |kind: &str, payload: Value| {
            let mut request = payload;
            request["kind"] = json!(kind);
            request["version"] = json!(super::SCHEMA_VERSION);
            let input = request.to_string();
            let mut out = IcBuf::default();
            let status = ic_native_update(
                core,
                input.as_ptr(),
                u32::try_from(input.len()).unwrap(),
                &mut out,
            );
            assert_eq!(status, OK, "{request}");
            let reply: Value =
                serde_json::from_slice(std::slice::from_raw_parts(out.data, out.len as usize))
                    .unwrap();
            assert_eq!(ic_buf_free(out), OK);
            reply
        };

        let timer = |event, now_ms, shown| {
            update(
                "timer",
                json!({
                    "event": event, "now_ms": now_ms, "shown": shown, "text": "2s focus"
                }),
            )
        };
        assert_eq!(timer("start", 100, true)["delay_ms"], 1000);
        assert!(timer("toggle", 350, false)["delay_ms"].is_null());
        assert_eq!(timer("toggle", 900, false)["delay_ms"], 1750);
        assert_eq!(timer("tick", 3000, false)["ring"], true);
        assert_eq!(timer("tick", 3001, false)["ring"], false);

        let alarms = |event, now, id| {
            update(
                "alarm",
                json!({
                    "event": event, "now": now, "time_zone": "America/New_York", "text": "02:30", "id": id
                }),
            )
        };
        // On this date the wall clock skips from 01:59 to 03:00.
        let initial = alarms("add", 1_710_052_200, 0);
        assert_eq!(initial["deadline"], 1_710_055_800);
        let id = initial["rows"][0]["id"].as_u64().unwrap();
        assert_eq!(alarms("tick", 1_710_055_860, id)["ring"], true);
        assert_eq!(
            alarms("snooze", 1_710_055_860, id)["deadline"],
            1_710_056_160
        );
        assert!(alarms("disable", 1_710_055_861, id)["deadline"].is_null());

        let another = alarms("add", 1_710_055_861, 0);
        assert!(another["deadline"].is_i64());
        let off = update(
            "alarm",
            json!({
                "event": "settings", "now": 1_710_055_861, "time_zone": "America/New_York",
                "enabled": false, "sound": true,
            }),
        );
        assert!(off["deadline"].is_null());
        assert_eq!(off["enabled"], false);

        let notices = |event, now, power, percent| {
            update(
                "system_notice",
                json!({
                    "event": event, "now": now, "power": power, "percent": percent, "free_bytes": 100_000_000_000_u64
                }),
            )
        };
        assert!(notices("read", 1, "battery", 10)["badge"].is_string());
        assert!(notices("dismiss_battery", 2, "battery", 10)["badge"].is_null());
        assert!(notices("read", 14_402, "battery", 10)["badge"].is_string());
        assert!(notices("read", 14_403, "external", 10)["badge"].is_null());
        assert!(notices("read", 14_404, "none", 10)["badge"].is_null());

        let day = |event, fields: Value| {
            let mut payload = json!({ "event": event, "now": 1000, "time_zone": "UTC" });
            payload
                .as_object_mut()
                .unwrap()
                .extend(fields.as_object().unwrap().clone());
            update("day", payload)
        };
        let city = |name| json!({"body": json!({"results":[{"name": name, "latitude": 10, "longitude": 20}]}).to_string()});
        day("enable", json!({"enabled": true}));
        day("save_city", city("First"));
        day("open", json!({}));
        let first = day(
            "calendar",
            json!({"authorized": false, "events": [], "force": false}),
        );
        assert_eq!(first["calendar"], "Calendar access is off");
        let second = day("save_city", city("Second"));
        assert_eq!(second["weather_job"]["name"]["name"], "Second");
        let forecast = json!({
            "current":{"time":1000,"temperature_2m":12,"weather_code":0,"is_day":1},
            "hourly":{"time":[],"temperature_2m":[],"weather_code":[],"is_day":[]}
        })
        .to_string();
        let reply = day(
            "weather",
            json!({"place": first["weather_job"]["name"], "body": forecast}),
        );
        assert!(reply["weather"].is_null());
        let reply = day(
            "weather",
            json!({"place": second["weather_job"]["name"], "body": forecast}),
        );
        assert_eq!(reply["weather"][0]["condition"], "Clear");
        let closed = day("close", json!({}));
        let late_calendar = day(
            "calendar",
            json!({
                "authorized": true, "force": true,
                "events": [{
                    "id": "late", "title": "Late event", "start_unix": 1200,
                    "end_unix": 1800, "is_all_day": false
                }]
            }),
        );
        assert_eq!(late_calendar, closed);

        day("open", json!({}));
        let agenda = |force| json!({"authorized": false, "events": [], "force": force});
        let pending = day("calendar", agenda(true));
        assert!(pending["weather_job"].is_object());
        let closed = day("close", json!({}));
        assert_eq!(closed["loading"], false);
        assert_eq!(closed["weather_stale"], false);
        let late = day(
            "weather",
            json!({"place": pending["weather_job"]["name"], "body": null}),
        );
        assert_eq!(late["weather_stale"], false);
        assert_eq!(day("open", json!({}))["weather_failed"], false);
        assert!(day("calendar", agenda(true))["weather_job"].is_object());

        let usage = |event| update("usage", json!({"event": event, "now": 200}));
        assert_eq!(usage("open")["due"], json!([account]));
        assert_eq!(usage("refresh")["due"], json!([account]));
        usage("close");
        assert_eq!(usage("refresh")["due"], json!([]));
        let late = update(
            "usage",
            json!({"event":"complete", "now":200, "id": account_id, "error":"Late"}),
        );
        assert!(late["cards"][0]["error"].is_null());
        assert_eq!(usage("open")["due"], json!([account]));

        let commands = update(
            "launcher",
            json!({"event": "page_commands", "now": 1, "pages": {}}),
        );
        assert!(commands["query"].is_string());
        let query = update(
            "launcher",
            json!({"event": "query", "now": 1, "query": "Timer 90s focus"}),
        );
        assert!(
            query["rows"]
                .as_array()
                .unwrap()
                .iter()
                .any(|row| row["id"] == "timer:query")
        );
        let selected = update("launcher", json!({"event": "primary", "now": 1}));
        assert!(
            selected["effects"]
                .as_array()
                .unwrap()
                .iter()
                .any(|effect| effect["value"] == "timer:query")
        );

        assert_eq!(ic_core_close(core), OK);
    }
}

#[test]
fn island_settings_search_target_is_in_the_rendered_tab() {
    let source = include_str!("../../../../native/Islandcast/Settings/SettingsView.swift");
    let island = source
        .split_once("private var island: some View")
        .unwrap()
        .1
        .split_once("private var smallTools: some View")
        .unwrap()
        .0;
    assert!(island.contains("IslandPagesSettings(pages:"));
    let section = source
        .split_once("struct IslandPagesSettings: View")
        .unwrap()
        .1;
    assert!(section.contains(".jump(\"System Monitor\", state: state)"));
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

#[test]
fn text_and_history_host_routes_through_the_c_abi() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().as_os_str().as_encoded_bytes();
    // SAFETY: The handle is used serially and each returned buffer is freed once.
    unsafe {
        let mut core = ptr::null_mut();
        assert_eq!(
            ic_core_open(path.as_ptr(), path.len().try_into().unwrap(), &mut core),
            OK
        );
        let update = |mut request: Value| {
            request["version"] = json!(super::SCHEMA_VERSION);
            let input = request.to_string();
            let mut out = IcBuf::default();
            let status = ic_native_update(
                core,
                input.as_ptr(),
                input.len().try_into().unwrap(),
                &mut out,
            );
            let result = if status == OK {
                serde_json::from_slice(std::slice::from_raw_parts(out.data, out.len as usize))
                    .unwrap()
            } else {
                json!({ "status": status })
            };
            assert_eq!(ic_buf_free(out), OK);
            result
        };
        let cases = [
            (
                json!({"kind":"url_cleaner","text":"https://example.com/?utm_source=test&page=2"}),
                "text",
                json!("https://example.com/?page=2"),
            ),
            (
                json!({"kind":"history","event":"search","query":"","now":1}),
                "rows",
                json!([]),
            ),
            (
                json!({"kind":"history","event":"secret_begin","now":1}),
                "paused",
                json!(true),
            ),
            (
                json!({"kind":"history","event":"secret_end","now":1,"version_at_end":2}),
                "paused",
                json!(false),
            ),
            (
                json!({"kind":"emoji","event":"deliver","glyph":"👩‍💻","now":1}),
                "text",
                json!("👩‍💻"),
            ),
            (
                json!({"kind":"text_items","event":"quicklinks","query":""}),
                "rows",
                json!([]),
            ),
            (
                json!({"kind":"text_items","event":"snippets","query":""}),
                "rows",
                json!([]),
            ),
            (
                json!({"kind":"launcher","event":"calculator_history","query":"","now":1}),
                "rows",
                json!([]),
            ),
        ];
        let failures: Vec<_> = cases
            .into_iter()
            .filter_map(|(request, key, expected)| {
                let actual = update(request.clone());
                (actual[key] != expected).then_some((request, key, expected, actual))
            })
            .collect();
        assert_eq!(ic_core_close(core), OK);
        assert!(failures.is_empty(), "{failures:#?}");
    }
}

fn with_native(data: &std::path::Path, test: impl FnOnce(&dyn Fn(Value) -> Value)) {
    let path = data.as_os_str().as_encoded_bytes();
    // SAFETY: Each handle and buffer is used serially and freed once.
    unsafe {
        let mut core = ptr::null_mut();
        assert_eq!(
            ic_core_open(path.as_ptr(), path.len().try_into().unwrap(), &mut core),
            OK
        );
        test(&|mut request| {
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
                OK,
                "{request}"
            );
            let reply =
                serde_json::from_slice(std::slice::from_raw_parts(out.data, out.len as usize))
                    .unwrap();
            assert_eq!(ic_buf_free(out), OK);
            reply
        });
        assert_eq!(ic_core_close(core), OK);
    }
}

#[test]
fn native_clipboard_reuses_files_and_drops_secret_ocr_completions() {
    let directory = tempfile::tempdir().unwrap();
    let data = directory.path().join("Data");
    let file = directory.path().join("sample.pdf");
    std::fs::write(&file, b"synthetic pdf payload").unwrap();
    let file = file.canonicalize().unwrap();
    let mut store = core_rules::clipboard::History::open(&data.join("Clipboard"), 100_000).unwrap();
    store
        .create(
            core_rules::clipboard::Copy {
                content: core_rules::clipboard::Captured::Files(vec![file.clone()]),
                source: None,
            },
            100_000,
        )
        .unwrap();
    drop(store);
    with_native(&data, |update| {
        let history = |event: &str, values: Value| {
            let mut input = json!({"kind":"history","event":event,"now":100_000});
            input
                .as_object_mut()
                .unwrap()
                .extend(values.as_object().unwrap().clone());
            update(input)
        };
        let empty = json!({});
        let copy = |version, flavor, text: &str| json!({"board":{"version":version,"items":[[{"name":flavor,"text":text}]]}});
        assert_eq!(
            history("settings", json!({"indexed":true}))["indexed"],
            true
        );
        history("baseline", json!({"version_at_end":1}));
        history(
            "capture",
            copy(3, "public.utf8-plain-text", "synthetic-secret"),
        );
        let rows = history("search", json!({"query":"","files":true}));
        assert_eq!(rows["rows"].as_array().unwrap().len(), 1);
        let paste = history(
            "reuse",
            json!({"id":rows["rows"][0]["id"],"board":{"version":3},"target":123}),
        );
        assert_eq!(paste["write"]["file"], json!(file));
        assert_eq!(paste["delay_ms"], 80);
        let job = history("ocr_next", json!({"idle_ms":20_000}));
        assert_eq!(job["pdf"], true);
        assert!(job["ticket"].is_number());
        assert_eq!(history("secret_begin", empty.clone())["paused"], true);
        history("capture", copy(5, "public.utf8-plain-text", "prompt-only"));
        let end = history(
            "secret_end",
            json!({"version_at_end":5,"secret":"synthetic-secret"}),
        );
        assert_eq!(end["checkpoint"], true);
        history(
            "ocr_finish",
            json!({"ticket":job["ticket"],"text":"stale recognition","failed":false}),
        );
        for query in ["synthetic-secret", "prompt-only", "stale recognition"] {
            assert_eq!(history("search", json!({"query":query}))["rows"], json!([]));
        }
    });
}

#[test]
fn native_text_actions_preserve_templates_and_transfer_duplicates() {
    let directory = tempfile::tempdir().unwrap();
    with_native(directory.path(), |update| {
        let items = |event: &str, values: Value| {
            let mut input = json!({"kind":"text_items","event":event});
            input
                .as_object_mut()
                .unwrap()
                .extend(values.as_object().unwrap().clone());
            update(input)
        };
        let archive = directory.path().join("quicklinks.json");
        assert_eq!(
            items("quicklink_settings", json!({"enabled":true}))["enabled"],
            true
        );
        let link = items(
            "quicklink_save",
            json!({"name":"Example","link":"https://example.com/{argument name=Term}"}),
        );
        let id = &link["id"];
        let home = directory.path();
        let first = items("quicklink_open", json!({"id":id,"home":home}));
        assert_eq!(first["fields"][0]["name"], "Term");
        assert!(first["url"].is_null());
        let next = items(
            "quicklink_open",
            json!({"id":id,"home":home,"arguments":{"Term":"a/{uuid}"}}),
        );
        assert_eq!(next["url"], "https://example.com/a%2F%7Buuid%7D");
        assert_eq!(
            items("quicklink_export", json!({"path":archive}))["exported"],
            true
        );
        let imported = items("quicklink_import", json!({"path":archive}));
        assert_eq!(imported["duplicates"], 1);
        assert_eq!(imported["imported"], 0);

        let snippet = items(
            "snippet_save",
            json!({"name":"Example","keyword":"👩‍💻","body":"👩‍💻{cursor}{unknown}"}),
        );
        let id = &snippet["id"];
        let expanded = items("snippet_expand", json!({"id":id}));
        assert_eq!(expanded["text"], "👩‍💻{unknown}");
        assert_eq!(expanded["cursor"], 1);
        let replacement = items(
            "snippet_plan",
            json!({
                "text":expanded["text"],"cursor":expanded["cursor"],"field":"a👩‍💻",
                "start":6,"end":6,"trigger":"👩‍💻"
            }),
        );
        assert_eq!(replacement["start"], 1);
        assert_eq!(replacement["caret"], 6);
        let draft = items("snippet_edit", json!({"id":id}));
        std::fs::write(id.as_str().unwrap(), "external change").unwrap();
        let reply = items(
            "snippet_save",
            json!({"revision":draft["revision"],"name":"Example","body":"new body"}),
        );
        assert!(reply["error"].is_string());
        assert_eq!(
            std::fs::read_to_string(id.as_str().unwrap()).unwrap(),
            "external change"
        );
    });
}

#[cfg(target_os = "macos")]
#[test]
fn native_backup_refuses_unlocked_confirm_and_traversal() {
    let directory = tempfile::tempdir().unwrap();
    let data = directory.path().join("Data");
    std::fs::create_dir(&data).unwrap();
    let settings = data.join("settings.json");
    std::fs::write(&settings, "{}").unwrap();
    let token = format!("{}fixture", core_rules::backup::STAGE_PREFIX);
    let stage = directory.path().join(&token);
    std::fs::create_dir(&stage).unwrap();
    with_native(&data, |update| {
        assert_eq!(
            update(json!({"kind":"backup","event":"confirm","token":token}))["error"],
            "Restore needs the data lock."
        );
        assert!(stage.is_dir());
        for attempt in ["../Data".to_owned(), format!("{token}/../Data")] {
            assert_eq!(
                update(json!({"kind":"backup","event":"cancel","token":attempt}))["error"],
                "Invalid restore identifier."
            );
        }
        assert_eq!(std::fs::read_to_string(settings).unwrap(), "{}");
        assert!(stage.is_dir());
    });
}

#[cfg(target_os = "macos")]
#[test]
fn native_backup_validates_queues_and_applies_the_staged_archive_once() {
    let directory = tempfile::tempdir().unwrap();
    let data = directory.path().join("Data");
    std::fs::create_dir(&data).unwrap();
    let archive = directory.path().join("fixture.islandcast");
    let settings = data.join("settings.json");
    std::fs::write(&settings, r#"{"example":"exported"}"#).unwrap();
    with_native(&data, |update| {
        assert_eq!(
            update(json!({"kind":"backup","event":"startup"}))["ready"],
            true
        );
        assert_eq!(
            update(json!({"kind":"backup","event":"export","path":archive}))["skipped"],
            0
        );
        let preview = update(json!({"kind":"backup","event":"validate","path":archive}));
        assert!(preview["count"].is_number());
        std::fs::write(&archive, b"changed after validation").unwrap();
        std::fs::write(&settings, r#"{"example":"current"}"#).unwrap();
        assert_eq!(
            update(json!({"kind":"backup","event":"confirm","token":preview["token"]}))["queued"],
            true
        );
        assert_eq!(
            std::fs::read_to_string(&settings).unwrap(),
            r#"{"example":"current"}"#
        );
    });
    with_native(&data, |update| {
        assert_eq!(
            update(json!({"kind":"backup","event":"startup"}))["restored"],
            true
        );
        assert_eq!(
            std::fs::read_to_string(&settings).unwrap(),
            r#"{"example":"exported"}"#
        );
    });
    with_native(&data, |update| {
        assert_eq!(
            update(json!({"kind":"backup","event":"startup"}))["restored"],
            false
        );
    });
}

#[test]
fn native_calculator_records_only_accepted_results() {
    let directory = tempfile::tempdir().unwrap();
    with_native(directory.path(), |update| {
        let launcher = |mut values: Value| {
            values["kind"] = json!("launcher");
            values["now"] = json!(1);
            update(values)
        };
        launcher(json!({"event":"query","query":"20+22"}));
        let accepted = launcher(json!({"event":"primary"}));
        let calculation = accepted["effects"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["kind"] == "calculator_accept")
            .unwrap();
        assert_eq!(calculation["value"], "42");
        for _ in 0..2 {
            assert_eq!(
                launcher(json!({"event":"calculator_accept","row":calculation["history"]}))["saved"],
                true
            );
        }
        let history = launcher(json!({"event":"calculator_history","query":"42"}));
        assert_eq!(history["rows"].as_array().unwrap().len(), 1);
        assert_eq!(history["rows"][0]["text"], "42");
    });
}

#[test]
fn capture_commands_reach_the_launcher_with_alias_keycaps_and_switches() {
    use core_rules::capture::{Command, CommandSettings, Hotkey, Preferences, Store};

    let directory = tempfile::tempdir().unwrap();
    let store = Store::open(directory.path()).unwrap();
    store
        .save_preferences(&Preferences {
            color_picker: true,
            ..Preferences::default()
        })
        .unwrap();
    let hotkey = Some(Hotkey {
        key_code: Some(8),
        modifiers: (1 << 8) | (1 << 12),
    });
    for (command, alias, shown) in [
        (Command::PickColor, Some("dropper"), true),
        (Command::Text, None, false),
    ] {
        let settings = CommandSettings {
            alias: alias.map(str::to_owned),
            hotkey,
            shown,
        };
        store.save_command(command, &settings).unwrap();
    }
    drop(store);
    with_native(directory.path(), |update| {
        let launcher = |mut values: Value| {
            values["kind"] = json!("launcher");
            values["now"] = json!(1);
            update(values)
        };
        let ids = |reply: &Value| -> Vec<String> {
            reply["rows"]
                .as_array()
                .unwrap()
                .iter()
                .filter_map(|row| row["id"].as_str().map(str::to_owned))
                .filter(|id| id.starts_with("command:nc-"))
                .collect()
        };
        assert!(ids(&launcher(json!({"event":"query","query":"capture"}))).is_empty());
        launcher(json!({"event":"capture_commands"}));
        // A hidden command and a command behind a disabled switch stay out of search.
        assert_eq!(
            ids(&launcher(json!({"event":"query","query":"capture"}))),
            [
                "command:nc-screenshot-area",
                "command:nc-screenshot-display",
                "command:nc-edit-last-screenshot"
            ]
        );
        assert!(ids(&launcher(json!({"event":"query","query":"record area"}))).is_empty());
        let found = launcher(json!({"event":"query","query":"dropper"}));
        let row = found["rows"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["id"] == "command:nc-pick-color")
            .unwrap();
        assert_eq!(row["title"], "Pick Color");
        assert_eq!(row["symbol"], "eyedropper");
        assert_eq!(row["keycaps"], json!(["⌃", "⌘", "C"]));
        let run = launcher(json!({"event":"row","row":row["row"]}));
        assert!(
            run["effects"]
                .as_array()
                .unwrap()
                .contains(&json!({"kind":"command","value":"command:nc-pick-color"}))
        );
    });
}

#[test]
fn a_launcher_shortcut_collides_with_a_capture_shortcut() {
    use core_rules::capture::{Command, Hotkey, Store};

    let directory = tempfile::tempdir().unwrap();
    let store = Store::open(directory.path()).unwrap();
    let mut settings = store.command(Command::Text).unwrap();
    settings.hotkey = Some(Hotkey {
        key_code: Some(8),
        modifiers: (1 << 8) | (1 << 12),
    });
    store.save_command(Command::Text, &settings).unwrap();
    drop(store);
    with_native(directory.path(), |update| {
        let collision = |key_code: u16| {
            update(json!({ "kind": "shortcut", "settings": {}, "proposed": {
                "key_code": key_code, "modifiers": {
                    "command": true, "option": false, "control": true, "shift": false, "function": false
                } } }))["collision"]
                .clone()
        };
        assert_eq!(collision(8), true);
        assert_eq!(collision(9), false);
    });
}
