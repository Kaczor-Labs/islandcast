//! The tool wrappers against fake executables. Every fake is written once, before any test
//! spawns one, so no child can inherit a script still open for writing (`ETXTBSY`).

use std::ffi::OsString;
use std::fs;
use std::io::ErrorKind;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::sync::OnceLock;

use islandcast_linux::wayland_tools::{Tools, parse_hex};

const FAKES: &[(&str, &str, &str)] = &[
    (
        "ok",
        "wl-copy",
        r#"[ "$1 $2" = "--type text/plain" ] && [ "$(cat)" = "hello" ]"#,
    ),
    (
        "ok",
        "wl-paste",
        r#"case "$*" in
  "--list-types") printf 'text/plain\nimage/png\n' ;;
  "--no-newline") printf 'clip' ;;
  "--no-newline --type image/png") printf 'PNG' ;;
  *) echo "Clipboard content is not available as requested type" >&2; exit 1 ;;
esac"#,
    ),
    ("ok", "slurp", r#"printf '10,20 300x40\n'"#),
    (
        "ok",
        "grim",
        r#"[ "$1|$2|$3" = "-g|10,20 300x40|-" ] && printf 'PNGDATA'"#,
    ),
    (
        "ok",
        "tesseract",
        r#"[ "$*" = "stdin stdout -l eng" ] && [ "$(cat)" = PNGDATA ] && printf ' Hello, world \n\f'"#,
    ),
    (
        "ok",
        "hyprpicker",
        r#"[ "$1" = --format=hex ] && printf 'loading\n#7aa2f7\n'"#,
    ),
    ("empty", "wl-paste", "echo 'Nothing is copied' >&2; exit 1"),
    ("empty", "slurp", "echo 'selection cancelled' >&2; exit 1"),
    ("empty", "hyprpicker", "exit 0"),
    ("bad", "wl-copy", "exit 3"),
    ("bad", "slurp", r#"printf '0,0 10x10\n'"#),
    ("bad", "grim", "echo 'no output found' >&2; exit 1"),
    ("bad", "hyprpicker", r#"printf 'oops\n'"#),
    // 200,000 bytes each way, past any pipe buffer, through the same tool chain.
    ("big", "slurp", r#"printf '0,0 10x10\n'"#),
    ("big", "grim", r#"head -c 200000 /dev/zero | tr '\000' x"#),
    ("big", "tesseract", "cat"),
];

fn tools(kind: &str) -> Tools {
    static ROOT: OnceLock<PathBuf> = OnceLock::new();
    let root = ROOT.get_or_init(|| {
        let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("wayland-tools");
        let _ = fs::remove_dir_all(&root);
        for (kind, name, body) in FAKES {
            let dir = root.join(kind);
            fs::create_dir_all(&dir).unwrap();
            let path = dir.join(name);
            fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
            fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        }
        root
    });
    Tools::with_path(Some(OsString::from(root.join(kind))))
}

#[test]
fn copy_sends_the_bytes_on_stdin_with_their_type() {
    tools("ok").copy(b"hello", Some("text/plain")).unwrap();
    assert!(tools("ok").copy(b"other", Some("text/plain")).is_err());
    assert!(tools("bad").copy(b"hello", None).is_err());
}

#[test]
fn paste_reads_the_clipboard_and_treats_empty_as_none() {
    assert_eq!(tools("ok").paste(None).unwrap(), Some(b"clip".to_vec()));
    assert_eq!(
        tools("ok").paste(Some("image/png")).unwrap(),
        Some(b"PNG".to_vec())
    );
    assert!(tools("ok").paste(Some("text/html")).is_err());
    assert_eq!(tools("empty").paste(None).unwrap(), None);
    assert_eq!(
        tools("ok").clipboard_types().unwrap(),
        ["text/plain", "image/png"]
    );
    assert_eq!(
        tools("empty").clipboard_types().unwrap(),
        Vec::<String>::new()
    );
}

#[test]
fn recognize_region_pipes_grim_into_tesseract() {
    assert_eq!(
        tools("ok").recognize_region("eng").unwrap().as_deref(),
        Some("Hello, world")
    );
    assert_eq!(tools("empty").recognize_region("eng").unwrap(), None);
    let error = tools("bad").recognize_region("eng").unwrap_err();
    assert!(error.to_string().contains("no output found"), "{error}");
}

#[test]
fn screenshot_region_is_the_grim_png_of_the_slurp_selection() {
    assert_eq!(
        tools("ok").screenshot_region().unwrap().as_deref(),
        Some(&b"PNGDATA"[..])
    );
    assert_eq!(tools("empty").screenshot_region().unwrap(), None);
    let error = tools("bad").screenshot_region().unwrap_err();
    assert!(error.to_string().contains("no output found"), "{error}");
}

#[test]
fn recognize_region_moves_payloads_over_the_pipe_buffer() {
    let text = tools("big").recognize_region("eng").unwrap().unwrap();
    assert_eq!(text.len(), 200_000);
    assert!(text.bytes().all(|byte| byte == b'x'));
}

#[test]
fn pick_color_formats_hex_like_core() {
    assert_eq!(
        tools("ok").pick_color().unwrap().as_deref(),
        Some("#7AA2F7")
    );
    assert_eq!(tools("empty").pick_color().unwrap(), None);
    assert_eq!(
        tools("bad").pick_color().unwrap_err().kind(),
        ErrorKind::InvalidData
    );
    assert_eq!(parse_hex(" #a0b1C2 ").as_deref(), Some("#A0B1C2"));
    assert_eq!(parse_hex("a0b1c2"), None);
}

#[test]
fn a_missing_tool_is_not_found() {
    let error = tools("empty").copy(b"x", None).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::NotFound);
}
