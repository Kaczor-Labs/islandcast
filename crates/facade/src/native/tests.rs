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
        let current = invoke(r#"{"version":2,"kind":"clipboard_preference"}"#);
        assert_eq!(ic_core_close(core), OK);
        assert_eq!(missing, (crate::INVALID_ENVELOPE, false));
        assert_eq!(future, (crate::UNSUPPORTED_VERSION, false));
        assert_eq!(malformed, (crate::INVALID_ENVELOPE, false));
        assert_eq!(current, (OK, true));
    }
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
