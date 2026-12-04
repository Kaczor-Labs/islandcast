use std::fs;

use rusqlite::Connection;
use serde_json::Value;
use tempfile::tempdir;

use super::{
    BEFORE_RESTORE_PREFIX, Error, INCOMPLETE, MANIFEST, STAGE_PREFIX, compose, prepare_install,
    sweep_stages, validate,
};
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
fn rejects_missing_or_incompatible_window_management_tables() {
    let source = tempdir().unwrap();
    let bundle = tempdir().unwrap();
    let database = "window-management.sqlite3";
    window_management::WindowStore::open(source.path()).unwrap();
    compose(source.path(), bundle.path(), "1.2.3").unwrap();
    let path = bundle.path().join(database);
    let valid = fs::read(&path).unwrap();
    let mut accepted = Vec::new();
    for table in ["settings", "sizes", "shortcuts"] {
        for replacement in ["", " (unexpected TEXT)"] {
            fs::write(&path, &valid).unwrap();
            let connection = Connection::open(&path).unwrap();
            connection
                .execute_batch(&format!("DROP TABLE {table}"))
                .unwrap();
            if !replacement.is_empty() {
                connection
                    .execute_batch(&format!("CREATE TABLE {table}{replacement}"))
                    .unwrap();
            }
            drop(connection);
            if !matches!(validate(bundle.path()), Err(Error::Damaged)) {
                accepted.push((table, replacement));
            }
        }
    }
    assert!(accepted.is_empty(), "accepted invalid tables: {accepted:?}");
}

#[test]
fn restore_imports_window_management_records_into_a_fresh_store() {
    use window_management::{ActionId, BuiltIn, Chord, Modifiers, Settings, Shortcut, SizeDraft};

    let source = tempdir().unwrap();
    let bundle = tempdir().unwrap();
    let install = tempdir().unwrap();
    let database = "window-management.sqlite3";
    let action = ActionId::BuiltIn(BuiltIn::MoveLeft);
    let shortcut = Shortcut::Chord(Chord {
        key_code: 0,
        modifiers: Modifiers {
            command: true,
            ..Default::default()
        },
    });
    let mut store = window_management::WindowStore::open(source.path()).unwrap();
    store
        .set_settings(Settings {
            enabled: true,
            ..Settings::default().with_gap(12)
        })
        .unwrap();
    store
        .create_size(SizeDraft {
            name: "Example".into(),
            ..Default::default()
        })
        .unwrap();
    store.set_shortcut(action, Some(shortcut), &[]).unwrap();
    let expected = store.export_backup().unwrap();
    let raw = Connection::open(source.path().join(database)).unwrap();
    raw.execute_batch(
        "CREATE TABLE unrelated (value TEXT);
         INSERT INTO sizes VALUES ('invalid id', '{}');
         INSERT INTO shortcuts VALUES ('unknown action', '{}');",
    )
    .unwrap();
    compose(source.path(), bundle.path(), "1.2.3").unwrap();
    assert_eq!(validate(bundle.path()).unwrap(), 1);
    prepare_install(bundle.path(), source.path(), install.path()).unwrap();

    let restored = window_management::WindowStore::open(install.path()).unwrap();
    assert_eq!(restored.export_backup().unwrap(), expected);
    let raw = Connection::open(install.path().join(database)).unwrap();
    let counts: (i64, i64, i64) = raw
        .query_row(
            "SELECT (SELECT count(*) FROM sizes), (SELECT count(*) FROM shortcuts),
                (SELECT count(*) FROM sqlite_schema WHERE name = 'unrelated')",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap();
    assert_eq!(counts, (1, 1, 0));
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
fn backup_restores_archive_and_bluetooth_settings_but_keeps_machine_local_files() {
    let source = tempdir().unwrap();
    let bundle = tempdir().unwrap();
    let old_data = tempdir().unwrap();
    let install = tempdir().unwrap();
    let carried = [
        ("archive-settings.json", r#"{"enabled":false}"#),
        ("bluetooth-settings.json", r#"{"threshold":15}"#),
    ];
    let local = ["mac-tools-journal.json", "script-commands-folder"];
    for (name, text) in carried {
        fs::write(source.path().join(name), text).unwrap();
        fs::write(old_data.path().join(name), "{}").unwrap();
    }
    for name in local {
        fs::write(source.path().join(name), "other machine").unwrap();
        fs::write(old_data.path().join(name), "this machine").unwrap();
    }

    compose(source.path(), bundle.path(), "0.1.0").unwrap();
    assert_eq!(validate(bundle.path()).unwrap(), carried.len());
    prepare_install(bundle.path(), old_data.path(), install.path()).unwrap();
    for (name, text) in carried {
        assert_eq!(fs::read_to_string(install.path().join(name)).unwrap(), text);
    }
    for name in local {
        assert!(
            !bundle.path().join(name).exists(),
            "{name} left the machine"
        );
        assert_eq!(
            fs::read_to_string(install.path().join(name)).unwrap(),
            "this machine"
        );
    }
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

fn copy_text(history: &mut clipboard::History, text: &str) {
    let copy = clipboard::Copy {
        content: clipboard::Captured::Text(text.into()),
        source: None,
    };
    history.create(copy, 1).unwrap();
}

fn clip_texts(history: &clipboard::History) -> Vec<String> {
    let mut texts: Vec<String> = history
        .list()
        .unwrap()
        .entries
        .into_iter()
        .map(|entry| match entry.content {
            clipboard::Content::Text(text) => text,
            other => format!("{other:?}"),
        })
        .collect();
    texts.sort();
    texts
}

/// Reads a restored folder the way the app does when it starts.
fn launcher_settings(data: &std::path::Path) -> crate::launcher::palette::Palette {
    use crate::launcher::{index::Index, palette::Palette, stored::Stored};
    let mut palette = Palette::new(Index::default());
    Stored::from_json(&fs::read_to_string(data.join("settings.json")).unwrap()).apply(&mut palette);
    palette
}

#[test]
fn a_backup_restored_into_an_empty_folder_reads_back_at_start() {
    let source = tempdir().unwrap();
    let bundle = tempdir().unwrap();
    let parent = tempdir().unwrap();
    let install = tempdir().unwrap();
    let data = source.path();
    fs::write(
        data.join("settings.json"),
        r#"{"favoriteApps":["example.test"],"launcherAliases":{"n":"example.test"},"launcherShowsSuggestions":false}"#,
    )
    .unwrap();
    copy_text(
        &mut clipboard::History::open(&data.join("Clipboard"), 1).unwrap(),
        "kept clip",
    );
    emoji::Store::open(data)
        .unwrap()
        .replace_pins(&["🐈".into()])
        .unwrap();

    compose(data, bundle.path(), "0.1.0").unwrap();
    validate(bundle.path()).unwrap();
    // A Mac that never ran Islandcast has no data folder yet.
    let empty = parent.path().join("Islandcast");
    prepare_install(bundle.path(), &empty, install.path()).unwrap();

    let restored = install.path();
    let palette = launcher_settings(restored);
    assert_eq!(palette.favorites.keys(), ["example.test"]);
    assert_eq!(
        palette.aliases.all().get("n").map(String::as_str),
        Some("example.test")
    );
    assert!(!palette.shows_suggestions);
    let history = clipboard::History::open(&restored.join("Clipboard"), 1).unwrap();
    assert_eq!(history.storage(), clipboard::Storage::Persistent);
    assert_eq!(clip_texts(&history), ["kept clip"]);
    assert_eq!(
        emoji::Store::open(restored)
            .unwrap()
            .library()
            .unwrap()
            .pins,
        ["🐈"]
    );
}

#[test]
fn an_older_backup_with_top_level_clipboard_history_restores_where_the_app_opens_it() {
    let source = tempdir().unwrap();
    let bundle = tempdir().unwrap();
    let old_data = tempdir().unwrap();
    let install = tempdir().unwrap();
    let data = source.path();
    // The older layout kept history and its images at the top of the data folder.
    copy_text(
        &mut clipboard::History::open(data, 1).unwrap(),
        "older clip",
    );
    fs::write(data.join("images/clip-demo.png"), [0, 1, 2, 255]).unwrap();
    Connection::open(data.join("clipboard.sqlite3"))
        .unwrap()
        .execute(
            "INSERT INTO items (kind, value, copied_at) VALUES (2, 'clip-demo.png', 1)",
            [],
        )
        .unwrap();
    copy_text(
        &mut clipboard::History::open(&old_data.path().join("Clipboard"), 1).unwrap(),
        "clip on this Mac",
    );

    compose(data, bundle.path(), "0.1.0").unwrap();
    validate(bundle.path()).unwrap();
    prepare_install(bundle.path(), old_data.path(), install.path()).unwrap();

    let history = clipboard::History::open(&install.path().join("Clipboard"), 1).unwrap();
    let texts = clip_texts(&history);
    assert!(
        texts.contains(&"older clip".to_owned()),
        "restored {texts:?}"
    );
    assert!(
        !texts.contains(&"clip on this Mac".to_owned()),
        "restored {texts:?}"
    );
    assert_eq!(
        fs::read(install.path().join("Clipboard/images/clip-demo.png")).unwrap(),
        [0, 1, 2, 255]
    );
}

#[cfg(unix)]
#[test]
fn a_restore_that_fails_half_way_leaves_the_live_folder_as_it_was() {
    let source = tempdir().unwrap();
    let bundle = tempdir().unwrap();
    let live = tempdir().unwrap();
    let install = tempdir().unwrap();
    fs::write(
        source.path().join("settings.json"),
        r#"{"favoriteApps":["from.backup"]}"#,
    )
    .unwrap();
    emoji::Store::open(source.path())
        .unwrap()
        .replace_pins(&["🐈".into()])
        .unwrap();
    compose(source.path(), bundle.path(), "0.1.0").unwrap();
    validate(bundle.path()).unwrap();

    let live = live.path();
    fs::write(
        live.join("settings.json"),
        r#"{"favoriteApps":["on.this.mac"]}"#,
    )
    .unwrap();
    emoji::Store::open(live)
        .unwrap()
        .replace_pins(&["🐕".into()])
        .unwrap();
    // A socket cannot be carried into the replacement, so the install stops after the archive's
    // own files are already in place.
    let _socket = std::os::unix::net::UnixListener::bind(live.join("helper.sock")).unwrap();

    assert!(matches!(
        prepare_install(bundle.path(), live, install.path()),
        Err(Error::Write(..))
    ));
    assert!(install.path().join("settings.json").is_file());
    assert_eq!(launcher_settings(live).favorites.keys(), ["on.this.mac"]);
    assert_eq!(
        emoji::Store::open(live).unwrap().library().unwrap().pins,
        ["🐕"]
    );
}

#[test]
fn a_settings_file_with_one_bad_value_still_exports() {
    let source = tempdir().unwrap();
    let bundle = tempdir().unwrap();
    fs::write(
        source.path().join("settings.json"),
        r#"{"favoriteApps":["a"],"launcherShowsSuggestions":"yes"}"#,
    )
    .unwrap();
    fs::write(
        source.path().join("hyper-key.json"),
        r#"{"hyperKeyIncludesShift":"no"}"#,
    )
    .unwrap();

    compose(source.path(), bundle.path(), "0.1.0").unwrap();

    validate(bundle.path()).unwrap();
    let staged: Value =
        serde_json::from_slice(&fs::read(bundle.path().join("settings.json")).unwrap()).unwrap();
    assert_eq!(staged["favoriteApps"], serde_json::json!(["a"]));
}

#[test]
fn a_killed_runs_restore_stages_are_swept_and_nothing_else() {
    let parent = tempfile::tempdir().unwrap();
    let stage = parent.path().join(format!("{STAGE_PREFIX}abc123"));
    fs::create_dir_all(stage.join("bundle")).unwrap();
    fs::write(stage.join("bundle").join("settings.json"), "{}").unwrap();
    let data = parent.path().join("Islandcast");
    fs::create_dir(&data).unwrap();
    let other = parent.path().join(".another-app-restore-1");
    fs::create_dir(&other).unwrap();
    let file = parent.path().join(format!("{STAGE_PREFIX}note"));
    fs::write(&file, "kept").unwrap();
    let half_built = parent.path().join(format!("{BEFORE_RESTORE_PREFIX}a"));
    fs::create_dir_all(half_built.join("Snippets")).unwrap();
    fs::write(half_built.join(INCOMPLETE), "").unwrap();
    let empty = parent.path().join(format!("{BEFORE_RESTORE_PREFIX}b"));
    fs::create_dir(&empty).unwrap();
    let recovery = parent.path().join(format!("{BEFORE_RESTORE_PREFIX}c"));
    fs::create_dir(&recovery).unwrap();
    fs::write(recovery.join("settings.json"), "{}").unwrap();

    sweep_stages(parent.path()).unwrap();

    assert!(!stage.exists() && !half_built.exists() && !empty.exists());
    assert!(data.exists() && other.exists() && file.exists() && recovery.exists());
}

#[test]
fn a_missing_clipboard_image_is_left_out_and_the_rest_exports() {
    let source = tempdir().unwrap();
    let bundle = tempdir().unwrap();
    let clips = source.path().join("Clipboard");
    clipboard::History::open(&clips, 0).unwrap();
    fs::write(clips.join("images/clip-kept.png"), [1]).unwrap();
    let live = Connection::open(clips.join("clipboard.sqlite3")).unwrap();
    live.execute_batch(
        "INSERT INTO items (kind, value, copied_at) VALUES (2, 'clip-kept.png', 1);
         INSERT INTO items (kind, value, copied_at) VALUES (2, 'clip-gone.png', 2);",
    )
    .unwrap();
    fs::write(source.path().join("settings.json"), "{}").unwrap();

    let skipped = compose(source.path(), bundle.path(), "0.1.0").unwrap();

    assert_eq!(skipped, 1);
    validate(bundle.path()).unwrap();
    let staged = Connection::open(bundle.path().join("Clipboard/clipboard.sqlite3")).unwrap();
    let images: Vec<String> = staged
        .prepare("SELECT value FROM items WHERE kind = 2")
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(images, ["clip-kept.png"]);
    let queued: i64 = staged
        .query_row("SELECT count(*) FROM deleted_images", [], |row| row.get(0))
        .unwrap();
    assert_eq!(queued, 0, "the restore would delete an image it never had");
    assert!(bundle.path().join("settings.json").is_file());
}

#[test]
fn dictation_consent_and_crash_snapshot_stay_out_of_backups() {
    let data = tempfile::tempdir().unwrap();
    let bundle = tempfile::tempdir().unwrap();
    let install = tempfile::tempdir().unwrap();
    for name in crate::dictation::LOCAL_FILES {
        std::fs::write(data.path().join(name), b"local only").unwrap();
        assert!(!super::allows(std::path::Path::new(name), false));
    }
    super::compose(data.path(), bundle.path(), "test").unwrap();
    super::prepare_install(bundle.path(), data.path(), install.path()).unwrap();
    for name in crate::dictation::LOCAL_FILES {
        assert!(!bundle.path().join(name).exists());
        assert_eq!(
            std::fs::read(install.path().join(name)).unwrap(),
            b"local only"
        );
    }
}
