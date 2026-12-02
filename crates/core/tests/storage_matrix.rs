#![cfg(feature = "storage")]

use std::{env, fs, path::Path};

use islandcast_core::backup;
use islandcast_core::clipboard::{History, Storage, TypeFilter};
use islandcast_core::downloads_extras::Store;
use islandcast_core::storage::{State, StoreHealth, health};
use rusqlite::{Connection, OpenFlags};
use tempfile::tempdir;

const CLIPS: &str = "Clipboard/clipboard.sqlite3";
const WAL: &str = "Clipboard/clipboard.sqlite3-wal";
const DOWNLOADS: &str = "downloads-extras.sqlite3";
const READY: StoreHealth = StoreHealth {
    clipboard: State::Ready,
    downloads: State::Ready,
    indexed: true,
};

#[test]
fn bundled_storage_and_backup_matrix() {
    assert_eq!(rusqlite::version(), "3.54.1");
    let source = tempdir().unwrap();
    let data = source.path();
    assert_eq!(
        health(Some(data)),
        StoreHealth {
            clipboard: State::Missing,
            downloads: State::Missing,
            indexed: false,
        },
    );
    assert_eq!(fs::read_dir(data).unwrap().count(), 0);

    let clipboard = data.join("Clipboard");
    History::open(&clipboard, 0).unwrap();
    Store::open(data).unwrap();
    let downloads = Connection::open(data.join(DOWNLOADS)).unwrap();
    downloads
        .execute("INSERT INTO feature_records VALUES ('matrix', x'5b5d')", [])
        .unwrap();
    downloads
        .execute_batch("PRAGMA journal_mode=DELETE; BEGIN EXCLUSIVE;")
        .unwrap();
    assert_eq!(health(Some(data)).downloads, State::Busy);
    downloads.execute_batch("ROLLBACK").unwrap();

    let clips = Connection::open(data.join(CLIPS)).unwrap();
    clips
        .execute_batch(
            "PRAGMA wal_autocheckpoint=0;
         INSERT INTO items(kind, value, copied_at) VALUES (0, 'oldest marker', 1);
         WITH RECURSIVE seq(i) AS (SELECT 2 UNION ALL SELECT i+1 FROM seq WHERE i<1001)
         INSERT INTO items(kind, value, copied_at) SELECT 0, 'copy ' || i, i FROM seq;",
        )
        .unwrap();
    assert!(data.join(WAL).metadata().unwrap().len() > 32);
    assert_eq!(health(Some(data)), READY);
    fs::write(
        data.join("settings.json"),
        br#"{"favoriteApps":["example.test"]}"#,
    )
    .unwrap();

    let bundle = tempdir().unwrap();
    backup::compose(data, bundle.path(), "0.1.0").unwrap();
    assert_round_trip(data, bundle.path());

    let history = History::open(&clipboard, 1002).unwrap();
    assert_eq!(history.storage(), Storage::Persistent);
    assert_eq!(
        history.search("", TypeFilter::All).unwrap().entries.len(),
        1000
    );
    assert_eq!(
        history
            .search("oldest marker", TypeFilter::Text)
            .unwrap()
            .entries
            .len(),
        1,
    );
    drop(history);
    clips.execute_batch("DROP TABLE extraction_terms").unwrap();
    assert_eq!(
        health(Some(data)),
        StoreHealth {
            indexed: false,
            ..READY
        },
    );
    drop(clips);

    let broken = tempdir().unwrap();
    fs::create_dir(broken.path().join("Clipboard")).unwrap();
    fs::write(broken.path().join(CLIPS), b"unreadable").unwrap();
    assert_eq!(health(Some(broken.path())).clipboard, State::Unavailable);
    assert!(!health(Some(broken.path())).indexed);
    assert_eq!(fs::read(broken.path().join(CLIPS)).unwrap(), b"unreadable");
}

#[test]
fn baseline_storage_and_backup_matrix() {
    let fixtures = env::var_os("IC_BASELINE_FIXTURES");
    let root = fixtures.as_deref().map_or_else(
        || Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/native-cutover"),
        |root| Path::new(root).to_path_buf(),
    );
    if fixtures.is_none() && !root.exists() {
        eprintln!(
            "PENDING #199: baseline clipboard with WAL and FTS, downloads, settings and format 2 backup payload"
        );
        return;
    }

    let source = tempdir().unwrap();
    let baseline_bundle = tempdir().unwrap();
    copy_fixture(&root.join("data"), source.path());
    copy_fixture(&root.join("backup-payload"), baseline_bundle.path());
    let data = source.path();
    assert!(data.join(WAL).metadata().unwrap().len() > 32);
    assert!(unpinned(data) > 1000);
    assert_eq!(health(Some(data)), READY);
    assert_eq!(
        History::open(&data.join("Clipboard"), 0).unwrap().storage(),
        Storage::Persistent,
    );
    Store::open(data).unwrap();
    assert!(backup::validate(baseline_bundle.path()).unwrap() > 0);

    let restored = tempdir().unwrap();
    let empty = tempdir().unwrap();
    backup::prepare_install(baseline_bundle.path(), empty.path(), restored.path()).unwrap();
    assert_eq!(health(Some(restored.path())), READY);
    let history = History::open(&restored.path().join("Clipboard"), 0).unwrap();
    assert_eq!(history.storage(), Storage::Persistent);

    let candidate = tempdir().unwrap();
    backup::compose(data, candidate.path(), "0.1.0").unwrap();
    assert_round_trip(data, candidate.path());
}

fn assert_round_trip(data: &Path, bundle: &Path) {
    assert!(backup::validate(bundle).unwrap() >= 3);
    assert!(!bundle.join(WAL).exists());
    let old_data = tempdir().unwrap();
    fs::create_dir(old_data.path().join("Clipboard")).unwrap();
    fs::write(old_data.path().join(WAL), b"stale").unwrap();
    let install = tempdir().unwrap();
    backup::prepare_install(bundle, old_data.path(), install.path()).unwrap();
    let restored = install.path();
    assert!(!restored.join(WAL).exists());
    assert_eq!(health(Some(restored)), READY);
    assert_eq!(unpinned(restored), unpinned(data));
    assert_eq!(download_rows(restored), download_rows(data));
    assert_eq!(
        fs::read(restored.join("settings.json")).unwrap(),
        fs::read(data.join("settings.json")).unwrap(),
    );
}

fn unpinned(data: &Path) -> i64 {
    let db =
        Connection::open_with_flags(data.join(CLIPS), OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    db.query_row(
        "SELECT count(*) FROM items WHERE pinned_at IS NULL",
        [],
        |row| row.get(0),
    )
    .unwrap()
}

fn download_rows(data: &Path) -> Vec<(String, Vec<u8>)> {
    let db = Connection::open_with_flags(data.join(DOWNLOADS), OpenFlags::SQLITE_OPEN_READ_ONLY)
        .unwrap();
    db.prepare("SELECT name, payload FROM feature_records ORDER BY name")
        .unwrap()
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

fn copy_fixture(source: &Path, destination: &Path) {
    for entry in fs::read_dir(source).unwrap() {
        let entry = entry.unwrap();
        let kind = entry.file_type().unwrap();
        let output = destination.join(entry.file_name());
        if kind.is_dir() {
            fs::create_dir(&output).unwrap();
            copy_fixture(&entry.path(), &output);
        } else {
            assert!(
                kind.is_file(),
                "fixture must be a regular file or directory"
            );
            fs::copy(entry.path(), output).unwrap();
        }
    }
}
