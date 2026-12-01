use std::fs;

use rusqlite::Connection;
use serde_json::Value;
use tempfile::tempdir;

use super::{Error, MANIFEST, compose, prepare_install, validate};
use crate::{capture, clipboard, display_sound, downloads_extras, emoji, keyboard_mouse};
use crate::{text_items, window_management};

#[test]
fn round_trip_with_real_stores_and_uncheckpointed_wal() {
    let source = tempdir().unwrap();
    let bundle = tempdir().unwrap();
    let old_data = tempdir().unwrap();
    let install = tempdir().unwrap();
    let data = source.path();
    let clips = data.join("Clipboard");
    capture::Store::open(data).unwrap();
    clipboard::History::open(&clips, 0).unwrap();
    display_sound::Preferences::open(data).unwrap();
    downloads_extras::Store::open(data).unwrap();
    emoji::Store::open(data).unwrap();
    keyboard_mouse::Store::open(data).unwrap();
    text_items::quicklinks::Quicklinks::open(data).unwrap();
    window_management::WindowStore::open(data).unwrap();

    let live = Connection::open(data.join("emoji.sqlite3")).unwrap();
    live.execute_batch("PRAGMA journal_mode=WAL; PRAGMA wal_autocheckpoint=0;")
        .unwrap();
    live.execute("INSERT INTO pins VALUES (1, '🐈')", [])
        .unwrap();
    assert!(data.join("emoji.sqlite3-wal").is_file());

    let settings = r#"{"favoriteApps":["example.test"]}"#;
    fs::write(data.join("settings.json"), settings).unwrap();
    fs::write(
        data.join("launcher-ranking.json"),
        r#"{"example.test":{"anchor":2,"openedAt":1,"searchTerms":["cat"]}}"#,
    )
    .unwrap();
    fs::create_dir(data.join("Snippets")).unwrap();
    fs::write(data.join("Snippets/Café.MD"), "one\ntwo\n").unwrap();
    fs::write(clips.join("images/clip-demo.png"), [0, 1, 2, 255]).unwrap();
    fs::write(clips.join("images/.thumbnails/clip-demo.png"), [0]).unwrap();
    Connection::open(clips.join("clipboard.sqlite3"))
        .unwrap()
        .execute(
            "INSERT INTO items (kind, value, copied_at) VALUES (2, 'clip-demo.png', 1)",
            [],
        )
        .unwrap();

    let old_data = old_data.path();
    fs::write(old_data.join("unknown"), "untouched").unwrap();
    fs::write(old_data.join("emoji.sqlite3-wal"), "stale").unwrap();
    fs::create_dir(old_data.join("Snippets")).unwrap();
    fs::write(old_data.join("Snippets/old.md"), "old entry").unwrap();

    compose(data, bundle.path(), "1.2.3").unwrap();
    assert_eq!(validate(bundle.path()).unwrap(), 12);
    prepare_install(bundle.path(), old_data, install.path()).unwrap();

    let restored = install.path();
    let connection = Connection::open(restored.join("emoji.sqlite3")).unwrap();
    let pin: String = connection
        .query_row("SELECT glyph FROM pins", [], |row| row.get(0))
        .unwrap();
    assert_eq!(pin, "🐈");
    assert_eq!(
        fs::read_to_string(restored.join("settings.json")).unwrap(),
        settings
    );
    assert_eq!(
        fs::read_to_string(restored.join("Snippets/Café.MD")).unwrap(),
        "one\ntwo\n"
    );
    assert_eq!(
        fs::read(restored.join("Clipboard/images/clip-demo.png")).unwrap(),
        [0, 1, 2, 255]
    );
    assert_eq!(
        fs::read_to_string(restored.join("unknown")).unwrap(),
        "untouched"
    );
    assert!(!restored.join("Snippets/old.md").exists());
    assert!(!restored.join("emoji.sqlite3-wal").exists());
    assert!(!restored.join("Clipboard/images/.thumbnails").exists());
}

#[test]
fn backup_restores_hyper_key_preferences_but_keeps_the_local_recovery_journal() {
    use crate::hyper_key::{PhysicalKey, Preferences, QuickPress};

    let source = tempdir().unwrap();
    let bundle = tempdir().unwrap();
    let old_data = tempdir().unwrap();
    let install = tempdir().unwrap();
    let prefs = Preferences {
        key: PhysicalKey::CapsLock,
        includes_shift: false,
        quick_press: QuickPress::Escape,
        secure_input_compatibility: true,
    };
    let journal = "hyper-key-recovery.json";
    fs::write(source.path().join("hyper-key.json"), prefs.to_json()).unwrap();
    fs::write(source.path().join(journal), "other boot").unwrap();
    fs::write(old_data.path().join("hyper-key.json"), "{}").unwrap();
    fs::write(old_data.path().join(journal), "local boot").unwrap();

    compose(source.path(), bundle.path(), "0.1.0").unwrap();
    assert_eq!(validate(bundle.path()).unwrap(), 1);
    assert!(!bundle.path().join(journal).exists());
    prepare_install(bundle.path(), old_data.path(), install.path()).unwrap();
    assert_eq!(
        Preferences::from_json(&fs::read_to_string(install.path().join("hyper-key.json")).unwrap()),
        prefs
    );
    assert_eq!(
        fs::read_to_string(install.path().join(journal)).unwrap(),
        "local boot"
    );

    fs::write(bundle.path().join("hyper-key.json"), "invalid JSON").unwrap();
    assert!(matches!(validate(bundle.path()), Err(Error::Damaged)));
}

#[test]
fn rejects_both_other_versions_before_checking_the_payload() {
    let source = tempdir().unwrap();
    let bundle = tempdir().unwrap();
    let manifest = bundle.path().join(MANIFEST);
    compose(source.path(), bundle.path(), "0.1.0").unwrap();
    let mut value: Value = serde_json::from_slice(&fs::read(&manifest).unwrap()).unwrap();
    fs::write(bundle.path().join("settings.json"), "not JSON").unwrap();
    for format in [1, 3] {
        value["format"] = format.into();
        fs::write(&manifest, serde_json::to_vec(&value).unwrap()).unwrap();
        assert!(matches!(validate(bundle.path()), Err(Error::Format(found)) if found == format));
    }
}

#[test]
fn rejects_missing_unlisted_or_damaged_payloads() {
    let source = tempdir().unwrap();
    let bundle = tempdir().unwrap();
    fs::write(source.path().join("settings.json"), "{}").unwrap();
    compose(source.path(), bundle.path(), "0.1.0").unwrap();

    let settings = bundle.path().join("settings.json");
    fs::remove_file(&settings).unwrap();
    assert!(matches!(validate(bundle.path()), Err(Error::Damaged)));
    fs::write(&settings, "[] garbage").unwrap();
    assert!(matches!(validate(bundle.path()), Err(Error::Damaged)));
    fs::write(&settings, "{}").unwrap();
    fs::write(bundle.path().join("unknown"), "unlisted").unwrap();
    assert!(matches!(validate(bundle.path()), Err(Error::Damaged)));
}

#[test]
fn rejects_a_quicklinks_database_the_app_cannot_open() {
    let source = tempdir().unwrap();
    let bundle = tempdir().unwrap();
    text_items::quicklinks::Quicklinks::open(source.path()).unwrap();
    compose(source.path(), bundle.path(), "0.1.0").unwrap();
    let path = bundle.path().join("quicklinks.sqlite3");
    let db = Connection::open(path).unwrap();
    db.pragma_update(None, "user_version", 99).unwrap();
    assert!(matches!(validate(bundle.path()), Err(Error::Damaged)));
}

#[cfg(unix)]
#[test]
fn restore_keeps_snippet_links_that_were_excluded_from_the_archive() {
    use std::os::unix::fs::symlink;

    let source = tempdir().unwrap();
    let bundle = tempdir().unwrap();
    let install = tempdir().unwrap();
    let external = tempdir().unwrap();
    let target = external.path().join("personal.md");
    fs::write(&target, "external snippet").unwrap();
    let snippets = source.path().join("Snippets");
    fs::create_dir(&snippets).unwrap();
    symlink(&target, snippets.join("linked.md")).unwrap();
    fs::write(snippets.join("local.md"), "local snippet").unwrap();
    compose(source.path(), bundle.path(), "0.1.0").unwrap();
    assert_eq!(validate(bundle.path()).unwrap(), 1);

    prepare_install(bundle.path(), source.path(), install.path()).unwrap();
    assert_eq!(
        fs::read_link(install.path().join("Snippets/linked.md")).unwrap(),
        target
    );
    assert_eq!(
        fs::read_to_string(install.path().join("Snippets/local.md")).unwrap(),
        "local snippet"
    );
}
