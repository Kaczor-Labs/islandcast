use std::{fmt, fs};

use islandcast_core::{
    archives, capture, clipboard, day, downloads_extras, file_search, ipc, launcher, mac_tools,
    music, script_commands, taildrop, window_management,
};

fn command_rows<T: fmt::Debug, I: fmt::Display, const N: usize>(
    group: &str,
    variants: [T; N],
    id: impl Fn(T) -> I,
) -> impl Iterator<Item = String> {
    variants.into_iter().map(move |variant| {
        let name = format!("{group}.{variant:?}");
        format!("{name} {}", id(variant))
    })
}

#[test]
fn command_ids_match_the_gpui_baseline() {
    use downloads_extras::commands::Builtin;
    use launcher::{command::Command, system_action};

    let mut ids = Vec::new();
    ids.extend(command_rows("launcher", Command::ALL, Command::id));
    ids.extend(command_rows(
        "system",
        system_action::ALL,
        system_action::SystemAction::entry_id,
    ));
    ids.extend(command_rows(
        "archives",
        archives::Command::ALL,
        archives::Command::id,
    ));
    ids.extend(command_rows(
        "capture",
        capture::Command::ALL,
        capture::Command::id,
    ));
    ids.extend(command_rows(
        "clipboard",
        clipboard::Command::ALL,
        clipboard::Command::id,
    ));
    ids.extend(command_rows("downloads", Builtin::ALL, Builtin::entry_id));
    ids.extend(command_rows(
        "finder",
        mac_tools::Tweak::ALL,
        mac_tools::Tweak::id,
    ));
    ids.extend(command_rows(
        "music",
        music::Command::ALL,
        music::Command::id,
    ));
    ids.extend(command_rows(
        "window",
        window_management::BuiltIn::ALL,
        window_management::BuiltIn::id,
    ));

    let row: downloads_extras::scripts::Id = serde_json::from_str("7").unwrap();
    ids.push(format!("downloads.Script {}", row.entry_id()));
    ids.push(format!("day.Open {}", day::ENTRY_ID));
    ids.push(format!("script.Prefix {}", script_commands::ENTRY_PREFIX));
    ids.push(format!("taildrop.Status {}", taildrop::STATUS_ID));
    let devices = taildrop::parse_devices("192.0.2.1\tFixture Device");
    ids.push(format!("taildrop.Device {}", devices[0].id()));

    ids.sort_unstable();
    let baseline: Vec<_> = include_str!("fixtures/cutover/command-ids.txt")
        .lines()
        .collect();
    assert_eq!(
        ids, baseline,
        "command IDs allow existing launcher bindings to resolve"
    );
}

#[test]
fn legacy_formats_and_macos_floor_are_stable() {
    let cargo = include_str!("../../../.cargo/config.toml");
    let floor = cargo
        .lines()
        .filter_map(|line| line.split_once('='))
        .find_map(|(key, value)| (key.trim() == "MACOSX_DEPLOYMENT_TARGET").then(|| value.trim()));
    assert_eq!(floor, Some(r#""14.0""#));

    let output = tempfile::tempdir().unwrap();
    let path = output.path().join("snapshot");
    let policy = file_search::Policy {
        home: "/fixture".into(),
        roots: Vec::new(),
        ignores: Vec::new(),
        include_hidden: false,
    };
    file_search::snapshot::write(&path, &policy, &[], Default::default(), 0).unwrap();
    assert_eq!(&fs::read(path).unwrap()[..8], b"ICFILES3");

    assert_eq!(ipc::VERSION, 1);
    assert_eq!(launcher::stored::FILE_NAME, "settings.json");
    assert_eq!(launcher::ranking::FILE_NAME, "launcher-ranking.json");
    assert_eq!(archives::SETTINGS_FILE_NAME, "archive-settings.json");
    assert_eq!(
        islandcast_core::hyper_key::PREFERENCES_FILE_NAME,
        "hyper-key.json"
    );
    assert_eq!(
        islandcast_core::bluetooth::SETTINGS_FILE_NAME,
        "bluetooth-settings.json"
    );
    assert_eq!(
        islandcast_core::dictation::LOCAL_FILES,
        ["dictation.json", "dictation-volume.json"]
    );
    assert_eq!(mac_tools::JOURNAL_FILE, "mac-tools-journal.json");
    assert_eq!(day::FILE_NAME, "day.json");
    assert_eq!(islandcast_core::alarm::FILE_NAME, "alarms.json");
    assert_eq!(
        islandcast_core::transcription_server::Preferences::FILE_NAME,
        "transcription-sharing.json"
    );

    #[cfg(feature = "storage")]
    {
        use islandcast_core::{backup, text_items::quicklinks::Quicklinks};

        let mut quicklinks = Quicklinks::open(output.path()).unwrap();
        let db = rusqlite::Connection::open_with_flags(
            output.path().join("quicklinks.sqlite3"),
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )
        .unwrap();
        let version: u32 = db
            .pragma_query_value(None, "user_version", |row| row.get(0))
            .unwrap();
        assert_eq!(version, 1, "quicklinks SQLite format");
        let legacy =
            br#"{"version":1,"quicklinks":[{"name":"Fixture","link":"https://example.invalid/"}]}"#;
        quicklinks.import_json(legacy, 0).unwrap();
        assert_eq!(quicklinks.list().unwrap().len(), 1);
        let exported: serde_json::Value =
            serde_json::from_slice(&quicklinks.export_json().unwrap()).unwrap();
        assert_eq!(exported["version"], 1, "quicklinks export format");

        assert_eq!(backup::STAGE_PREFIX, ".islandcast-restore-");
        assert_eq!(backup::BEFORE_RESTORE_PREFIX, ".islandcast-before-restore-");
        assert_eq!(backup::INCOMPLETE, ".islandcast-incomplete");
    }
}
