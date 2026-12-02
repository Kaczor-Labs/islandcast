#![cfg(feature = "storage")]

use std::{fs, path::Path};

use islandcast_core::{
    archives::Job,
    backup,
    clipboard::{Content, History, Storage, TypeFilter},
    downloads_extras::{
        Store,
        queue::{JobKind, Queue, QueueKind, State},
    },
    launcher::stored::{self, Stored},
};
use rusqlite::{Connection, OpenFlags};
use serde_json::Value;

#[path = "cutover_fixtures/generate.rs"]
mod generate;

const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/cutover");
const CLIPBOARD: &str = "clipboard.sqlite3";
const WAL: &str = "clipboard.sqlite3-wal";
const DOWNLOADS: &str = "downloads-extras.sqlite3";
const JOURNAL: &str = "archives.json";
const NOW: i64 = 1_700_000_000;
const ROWS: usize = 1_001;
const OLDEST: &str = "oldest synthetic needle";
const PENDING: &str = "pending synthetic marker";
const DOWNLOAD: &str = "https://example.invalid/video";
const DISTILL: &str = "https://example.invalid/article";
const APP: &str = "org.example.fixture";
const ALIAS: &str = "Synthetic History";
const STAGE: &str = ".islandcast-extract-00000000-0000-4000-8000-000000000001";
const STAGED_FILE: &str = "partial.txt";
const STAGED_TEXT: &str = "synthetic partial output\n";

fn read_clipboard(path: &Path) {
    let db = Connection::open_with_flags(path.join(CLIPBOARD), OpenFlags::SQLITE_OPEN_READ_ONLY)
        .unwrap();
    for marker in [OLDEST, PENDING] {
        let matches: i64 = db
            .query_row(
                "SELECT count(*) FROM item_terms WHERE item_terms MATCH ?1",
                [format!("\"{marker}\"")],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(matches, 1, "saved FTS index for {marker}");
    }
    drop(db);

    let mut history = History::open(path, NOW * 1_000).unwrap();
    assert_eq!(history.storage(), Storage::Persistent);
    assert!(history.settings().index_text);
    // Saving with index_text enabled returns Recognition unless the store opened indexed.
    history
        .set_settings(history.settings().clone(), NOW * 1_000)
        .expect("clipboard must open with indexed == true");

    let retained = history.retained().unwrap();
    assert_eq!(retained.len(), ROWS);
    assert!(retained.iter().all(|entry| entry.pinned_at.is_none()));
    let resident = history.list().unwrap().entries;
    assert_eq!(resident.len(), 1_000);
    let oldest = Content::Text(OLDEST.into());
    assert!(!resident.iter().any(|entry| entry.content == oldest));

    for marker in [OLDEST, PENDING] {
        let matches = history
            .indexed_search(marker, TypeFilter::All)
            .unwrap()
            .expect("indexed search must be available")
            .run()
            .unwrap()
            .entries;
        assert_eq!(matches.len(), 1, "{marker}");
        assert_eq!(matches[0].content, Content::Text(marker.into()));
    }
}

fn read_downloads(path: &Path) {
    let mut store = Store::open(path).unwrap();
    for (queue, kind, source, state) in [
        (
            QueueKind::Downloads,
            JobKind::Video,
            DOWNLOAD,
            State::Waiting,
        ),
        (
            QueueKind::Distill,
            JobKind::Distill,
            DISTILL,
            State::Held(None),
        ),
    ] {
        let mut queue = Queue::open(&mut store, queue, NOW).unwrap();
        assert!(queue.take_recovery_notice().is_none());
        let jobs = queue.list(&store).unwrap();
        assert_eq!(jobs.len(), 1, "{kind:?}");
        assert_eq!(jobs[0].kind, kind);
        assert_eq!(jobs[0].source, source);
        assert_eq!(jobs[0].state, state);
    }
}

fn read_settings(path: &Path) {
    assert_eq!(stored::FILE_NAME, "settings.json");
    let json = fs::read_to_string(path.join("settings.json")).unwrap();
    let settings = Stored::from_json(&json);
    assert_eq!(settings.favorite_apps, [APP]);
    assert_eq!(settings.launcher_shows_suggestions, Some(false));
    assert_eq!(
        settings.launcher_aliases["command:clipboard-history"],
        ALIAS
    );
    assert!(settings.launcher_shortcut.is_some());
    assert!(settings.shortcut().is_none());
    assert_eq!(
        serde_json::from_str::<Value>(&settings.to_json()).unwrap(),
        serde_json::from_str::<Value>(&json).unwrap(),
        "legacy settings keys and values"
    );
}

#[test]
fn baseline_fixtures_open_with_indexing_enabled() {
    let fixtures = Path::new(FIXTURES);
    let working = tempfile::tempdir().unwrap();
    for file in [CLIPBOARD, WAL, DOWNLOADS, "settings.json"] {
        fs::copy(fixtures.join(file), working.path().join(file))
            .unwrap_or_else(|error| panic!("baseline fixture {file}: {error}"));
    }

    // Open a copy of the main file alone to prove the final commit really needs WAL replay.
    let main_file_only = tempfile::tempdir().unwrap();
    let db = main_file_only.path().join(CLIPBOARD);
    fs::copy(fixtures.join(CLIPBOARD), &db).unwrap();
    let db = Connection::open_with_flags(db, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    let count: i64 = db
        .query_row("SELECT count(*) FROM items", [], |row| row.get(0))
        .unwrap();
    assert_eq!(usize::try_from(count).unwrap(), ROWS - 1);
    read_clipboard(working.path());
    read_downloads(working.path());
    read_settings(working.path());

    let journal = fs::read_to_string(fixtures.join(JOURNAL)).unwrap();
    let jobs = Job::decode(&journal);
    assert_eq!(jobs.len(), 1);
    let job = &jobs[0];
    assert_eq!(job.archive, Path::new("synthetic.zip"));
    assert!(!job.in_place);
    assert!(job.needs_password);
    let stopped = job.stopped.expect("staged job must have a checkpoint");
    assert_eq!(
        stopped.size,
        fixtures.join(&job.archive).metadata().unwrap().len()
    );
    assert_eq!(stopped.stopped_at, NOW as u64);
    assert_eq!(job.staging(), Path::new(STAGE));
    assert_eq!(job.side_file(), Path::new("synthetic.zip.hatchzip"));
    assert_eq!(
        fs::read_to_string(fixtures.join(job.staging()).join(STAGED_FILE)).unwrap(),
        STAGED_TEXT
    );
    assert_eq!(Job::encode(&jobs).unwrap(), journal.as_bytes());

    let payload = fixtures.join("backup-format-2");
    let bundle = tempfile::tempdir().unwrap();
    let bundle = bundle.path();
    // prepare_install hard-links these files into the restored data directory.
    for file in ["manifest.json", CLIPBOARD, DOWNLOADS, "settings.json"] {
        fs::copy(payload.join(file), bundle.join(file)).unwrap();
    }
    let manifest: Value =
        serde_json::from_slice(&fs::read(bundle.join("manifest.json")).unwrap()).unwrap();
    assert_eq!(manifest["format"], 2);
    assert_eq!(manifest["payload"], "islandcast");
    assert_eq!(backup::EXTENSION, "islandcast");
    assert_eq!(backup::validate(bundle).unwrap(), 3);
    let restored = tempfile::tempdir().unwrap();
    let empty = tempfile::tempdir().unwrap();
    backup::prepare_install(bundle, empty.path(), restored.path()).unwrap();
    read_clipboard(&restored.path().join("Clipboard"));
    read_downloads(restored.path());
    read_settings(restored.path());
}
