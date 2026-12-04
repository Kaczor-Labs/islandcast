use std::ffi::c_void;
use std::ptr;

use serde_json::{Value, json};

use super::*;
use crate::{OK, ic_buf_free};

#[test]
fn abi_retina_drag_stays_on_the_starting_display() {
    let display = IcRect::from(Rect {
        x: -100.0,
        y: -15.0,
        width: 100.0,
        height: 75.0,
    });
    let mut crop = IcCrop::default();
    // SAFETY: All inputs are passed by value and crop is a writable output slot.
    assert_eq!(
        unsafe { ic_capture_crop(display, 200, 150, -10.25, 3.25, 15.0, 20.25, &mut crop) },
        OK
    );
    assert_eq!((crop.x, crop.y, crop.width, crop.height), (179, 36, 21, 35));
    // SAFETY: All inputs are passed by value and crop is a writable output slot.
    assert_eq!(
        unsafe { ic_capture_crop(display, 200, 150, -5.0, 0.0, -5.0, 0.0, &mut crop) },
        OK
    );
    assert_eq!(crop.width, 0);
    // SAFETY: All inputs are passed by value and crop is a writable output slot.
    assert_eq!(
        unsafe { ic_capture_crop(display, 200, 150, 2.0, 0.0, -20.0, 20.0, &mut crop) },
        INVALID_ARGUMENT
    );
    assert_eq!(crop.width, 0);
}

#[test]
fn abi_editor_keeps_sixty_changes_and_renders_the_original_scale() {
    let folder = tempfile::tempdir().unwrap();
    let source = folder.path().join("original.rgba");
    std::fs::write(&source, vec![255; 128 * 64 * 4]).unwrap();
    let mut editor = ptr::null_mut();
    let mut call = |value: Value, image: Option<&mut (u32, u32, f64)>| {
        let payload = value.to_string();
        let mut out = IcBuf::default();
        let context = image.map_or(ptr::null_mut(), |image| ptr::from_mut(image).cast());
        // SAFETY: All borrowed inputs and outputs remain live and disjoint. The callback
        // only updates context synchronously.
        unsafe {
            assert_eq!(
                ic_capture_edit(
                    &mut editor,
                    payload.as_ptr(),
                    payload.len() as u32,
                    None,
                    Some(image_size),
                    context,
                    &mut out
                ),
                OK,
                "{payload}"
            );
            let state = if out.data.is_null() {
                Value::Null
            } else {
                serde_json::from_slice(std::slice::from_raw_parts(out.data, out.len as usize))
                    .unwrap()
            };
            assert_eq!(ic_buf_free(out), OK);
            state
        }
    };
    call(
        json!({"op":"open","source":source,"width":128,"height":64,"scale":2.0,"seed":0}),
        None,
    );
    for _ in 0..61 {
        call(json!({"op":"deselect"}), None);
        call(json!({"op":"down","x":10,"y":12}), None);
        call(json!({"op":"up","x":50,"y":40,"distance":40}), None);
    }
    for _ in 0..60 {
        assert_eq!(call(json!({"op":"deselect"}), None)["undo"], true);
        call(json!({"op":"undo"}), None);
    }
    assert_eq!(call(json!({"op":"deselect"}), None)["undo"], false);
    for (key, modifiers, source, pointer_ms, action) in [
        ("enter", 0, None, None, "copy"),
        ("s", 1, None, None, "save"),
        ("s", 3, None, None, "save_as"),
        ("delete", 1, None, None, "discard"),
        ("c", 1, Some(i64::MAX), Some(50), "handled"),
        ("c", 1, Some(i64::MAX), Some(600), "copy"),
    ] {
        assert_eq!(
            call(
                json!({"op":"key","key":key,"modifiers":modifiers,
            "source":source,"pointer_ms":pointer_ms,"repeat":false}),
                None
            )["key_action"],
            action
        );
    }
    call(json!({"op":"tool","number":5}), None);
    call(json!({"op":"down","x":90,"y":12}), None);
    call(json!({"op":"up","x":90,"y":12,"distance":0}), None);
    for (key, modifiers) in [("1", 0), ("c", 1), ("z", 1), ("enter", 0)] {
        assert_eq!(
            call(
                json!({"op":"key","key":key,"modifiers":modifiers,"repeat":false}),
                None
            )["key_action"],
            "pass"
        );
    }
    assert_eq!(
        call(
            json!({"op":"key","key":"escape","modifiers":0,"repeat":false}),
            None
        )["key_action"],
        "handled"
    );
    let mut rendered = (0, 0, 0.0);
    call(json!({"op":"render"}), Some(&mut rendered));
    assert_eq!(rendered, (128, 64, 2.0));
    call(json!({"op":"close"}), None);
    assert!(editor.is_null());
}

extern "C" fn image_size(context: *mut c_void, _: *const u8, width: u32, height: u32, scale: f64) {
    // SAFETY: The caller provided a writable tuple of this type for the duration of rendering.
    unsafe {
        context
            .cast::<(u32, u32, f64)>()
            .write((width, height, scale))
    };
}

#[test]
fn abi_recording_switch_preserves_existing_capture_options() {
    use core_rules::capture::{Preferences, Store};

    let folder = tempfile::tempdir().unwrap();
    let store = Store::open(folder.path()).unwrap();
    std::fs::write(
        folder.path().join("settings.json"),
        r#"{"islandShowsInCaptures":false}"#,
    )
    .unwrap();
    store
        .save_preferences(&Preferences {
            edit_after_capture: true,
            ..Preferences::default()
        })
        .unwrap();
    let input = folder.path().as_os_str().as_encoded_bytes();
    for (recording, expected) in [(-1, false), (1, true), (-1, true), (0, false)] {
        let mut out = IcBuf::default();
        // SAFETY: The input and disjoint output remain live and the buffer is freed once.
        unsafe {
            assert_eq!(
                ic_capture_settings(input.as_ptr(), input.len() as u32, recording, &mut out),
                OK
            );
            let state: Value =
                serde_json::from_slice(std::slice::from_raw_parts(out.data, out.len as usize))
                    .unwrap();
            assert_eq!(state["recordingEnabled"], expected);
            assert_eq!(state["editAfterCapture"], true);
            assert_eq!(state["shareHost"], false);
            assert_eq!(state["captureSharesHost"], true);
            assert_eq!(ic_buf_free(out), OK);
        }
    }
}

#[test]
fn abi_recording_name_uses_the_core_date_rule_and_owner_check() {
    let folder = tempfile::tempdir().unwrap();
    let folder = folder.path();
    for (date, expected) in [
        (
            "2026-03-01 at 12.30.00",
            "Screen Recording 2026-03-01 at 12.30.00",
        ),
        ("2026-02-31 at 12.30.00", "Fallback"),
    ] {
        let source = folder.join(format!(
            "pending-{}-12345678-1234-1234-1234-123456789abc@Screen Recording {date}.mov",
            std::process::id()
        ));
        let json = json!({"source": source, "fallback": "Fallback"}).to_string();
        let mut out = IcBuf::default();
        // SAFETY: The input and disjoint output stay live and the buffer is freed once.
        unsafe {
            assert_eq!(
                ic_capture_recording_info(json.as_ptr(), json.len() as u32, &mut out),
                OK
            );
            let state: Value =
                serde_json::from_slice(std::slice::from_raw_parts(out.data, out.len as usize))
                    .unwrap();
            assert_eq!(state["stem"], expected);
            assert_eq!(state["orphan"], false);
            assert_eq!(ic_buf_free(out), OK);
        }
    }
}

fn store_call(folder: &std::path::Path, request: Value) -> (Status, Value) {
    let path = folder.as_os_str().as_encoded_bytes();
    let input = request.to_string();
    let mut out = IcBuf::default();
    // SAFETY: Both inputs and the disjoint output stay live and the buffer is freed once.
    unsafe {
        let status = store::ic_capture_store(
            path.as_ptr(),
            path.len() as u32,
            input.as_ptr(),
            input.len() as u32,
            &mut out,
        );
        let state = if out.data.is_null() {
            Value::Null
        } else {
            serde_json::from_slice(std::slice::from_raw_parts(out.data, out.len as usize)).unwrap()
        };
        assert_eq!(ic_buf_free(out), OK);
        (status, state)
    }
}

#[test]
fn abi_capture_store_keeps_five_distinct_picks_and_command_overrides() {
    let folder = tempfile::tempdir().unwrap();
    let call = |request: Value| {
        let (status, state) = store_call(folder.path(), request.clone());
        assert_eq!(status, OK, "{request}");
        state
    };
    let fresh = call(json!({"op":"read"}));
    assert_eq!(fresh["preferences"]["screenshots"], true);
    assert_eq!(fresh["preferences"]["colorPicker"], false);
    let ids: Vec<_> = fresh["commands"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["id"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(ids.len(), 8);
    assert_eq!(ids[3], "command:nc-capture-text");
    assert_eq!(fresh["commands"][7]["enabled"], false);

    // A pending pick from a disabled picker cannot publish or reach history.
    for record in [false, true] {
        let off = call(json!({"op":"color","rgb":[1.0, 0.0, 0.0],"record":record}));
        assert!(off["color"].is_null());
        assert_eq!(off["recent"], json!([]));
    }

    let on = call(json!({"op":"preferences","colorPicker":true,"colorFormat":"rgb"}));
    assert_eq!(on["preferences"]["colorPicker"], true);
    assert_eq!(on["preferences"]["screenshots"], true);
    assert_eq!(on["commands"][7]["enabled"], true);
    let shade = |index: u32| json!([f64::from(index) / 255.0, 0.0, 0.0]);
    // Formatting alone leaves history untouched until the host has copied the text.
    let formatted = call(json!({"op":"color","rgb":shade(9)}));
    assert_eq!(formatted["color"]["text"], "rgb(9, 0, 0)");
    assert_eq!(formatted["recent"], json!([]));
    for index in 1..=6 {
        call(json!({"op":"color","rgb":shade(index),"record":true}));
    }
    let again = call(json!({"op":"color","rgb":shade(3),"record":true}));
    assert_eq!(again["color"]["hex"], "#030000");
    let hexes = |state: &Value| -> Vec<String> {
        state["recent"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| row["hex"].as_str().unwrap().to_owned())
            .collect()
    };
    let expected = ["#030000", "#060000", "#050000", "#040000", "#020000"];
    assert_eq!(hexes(&again), expected);
    assert_eq!(again["recent"][0]["text"], "rgb(3, 0, 0)");

    // Copying an existing row uses the current format and keeps its place.
    call(json!({"op":"preferences","colorFormat":"hex"}));
    let copied = call(json!({"op":"color","hex":"#040000"}));
    assert_eq!(copied["color"]["text"], "#040000");
    assert_eq!(copied["color"]["rgb"], json!([4, 0, 0]));
    assert_eq!(hexes(&copied), expected);

    let pick = "command:nc-pick-color";
    call(json!({"op":"alias","id":pick,"alias":"dropper"}));
    call(json!({"op":"shown","id":pick,"shown":false}));
    let bound =
        call(json!({"op":"shortcut","id":pick,"keyCode":8,"modifiers":(1 << 8) | (1 << 9)}));
    let row = &bound["commands"][7];
    assert_eq!(row["title"], "Pick Color");
    assert_eq!(row["symbol"], "eyedropper");
    assert_eq!(row["alias"], "dropper");
    assert_eq!(row["shown"], false);
    assert_eq!(row["keyCode"], 8);
    assert_eq!(row["keycaps"], json!(["⇧", "⌘", "C"]));
    let cleared = call(json!({"op":"shortcut","id":pick,"keyCode":null,"modifiers":0}));
    assert!(cleared["commands"][7]["keycaps"].is_null());
    assert_eq!(cleared["commands"][7]["alias"], "dropper");

    for refused in [
        json!({"op":"shortcut","id":pick,"keyCode":8,"modifiers":0}),
        json!({"op":"shortcut","id":"command:settings","keyCode":8,"modifiers":256}),
        json!({"op":"preferences","screenshotFolder":"relative"}),
        json!({"op":"preferences","destination":"printer"}),
        json!({"op":"color","hex":"#04000"}),
        json!({"op":"color","rgb":[f64::NAN, 0.0, 0.0]}),
    ] {
        assert_eq!(
            store_call(folder.path(), refused.clone()).0,
            INVALID_ARGUMENT,
            "{refused}"
        );
    }
    let saved = call(
        json!({"op":"preferences","screenshotFolder":"/tmp","destination":"both","hevc":true}),
    );
    assert_eq!(saved["preferences"]["screenshotFolder"], "/tmp");
    assert_eq!(saved["preferences"]["destination"], "both");
    assert_eq!(saved["preferences"]["hevc"], true);
    assert_eq!(saved["preferences"]["colorPicker"], true);
}

#[test]
fn abi_capture_text_orders_rows_and_hints_supported_languages() {
    let call = |request: Value| {
        let input = request.to_string();
        let mut out = IcBuf::default();
        // SAFETY: The input and disjoint output stay live and the buffer is freed once.
        unsafe {
            let status = store::ic_capture_text(input.as_ptr(), input.len() as u32, &mut out);
            let reply = if out.data.is_null() {
                Value::Null
            } else {
                serde_json::from_slice(std::slice::from_raw_parts(out.data, out.len as usize))
                    .unwrap()
            };
            assert_eq!(ic_buf_free(out), OK);
            (status, reply)
        }
    };
    let (status, hints) = call(json!({
        "op":"languages","preferred":["pl-PL","en-GB","en-US","xx"],"supported":["en-US","pl-PL"]
    }));
    assert_eq!(status, OK);
    assert_eq!(hints, json!(["pl-PL", "en-US"]));

    let seen =
        |text: &str, x: f64, y: f64| json!({"text":text,"x":x,"y":y,"width":0.2,"height":0.1});
    let (status, read) = call(json!({"op":"order","observations":[
        seen(" second ", 0.5, 0.11), seen("after gap", 0.1, 0.6), seen("first", 0.1, 0.1),
        seen("next row", 0.1, 0.22), seen("  ", 0.1, 0.9)
    ]}));
    assert_eq!(status, OK);
    assert_eq!(read["text"], "first second\nnext row\n\nafter gap");
    assert_eq!(read["first"], "first second");
    let (status, empty) = call(json!({"op":"order","observations":[]}));
    assert_eq!(status, OK);
    assert!(empty["first"].is_null());
    assert_eq!(call(json!({"op":"order"})).0, INVALID_ARGUMENT);
}
