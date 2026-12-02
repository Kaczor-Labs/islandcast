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
        let update = |request: Value| {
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
