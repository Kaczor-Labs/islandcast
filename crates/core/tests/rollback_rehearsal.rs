#![cfg(feature = "storage")]

use std::{
    env, fs,
    path::{Path, PathBuf},
};

use islandcast_core::{
    backup,
    clipboard::{Captured, Content, Copy, History, Storage, TypeFilter},
    downloads_extras::{
        Store,
        queue::{Enqueued, JobKind, Queue, QueueKind, State},
    },
    launcher::stored::{self, Stored},
};
use rusqlite::{Connection, OpenFlags};
use serde_json::{Value, json};

const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/cutover");
const NOW: i64 = 1_700_000_000;
const MILLIS: i64 = NOW * 1_000;
const CLIPS: &str = "Clipboard/clipboard.sqlite3";
const WAL: &str = "Clipboard/clipboard.sqlite3-wal";
const DOWNLOADS: &str = "downloads-extras.sqlite3";
const SETTINGS: &str = stored::FILE_NAME;
const OLDEST: &str = "oldest synthetic needle";
const PENDING: &str = "pending synthetic marker";
const CANDIDATE: &str = "candidate rehearsal marker";
const EXTRA: &str = "candidate extra copy";
const VIDEO: &str = "https://example.invalid/video";
const ARTICLE: &str = "https://example.invalid/article";
const AUDIO: &str = "https://example.invalid/rehearsal";
const APP: &str = "org.example.fixture";
const ADDED_APP: &str = "org.example.candidate";

#[test]
fn rollback_rehearsal() {
    match env::var("ISLANDCAST_REHEARSAL_PHASE").as_deref() {
        Err(env::VarError::NotPresent) => {
            let exchange = tempfile::tempdir().unwrap();
            write_candidate(exchange.path());
            read_exchange(exchange.path());
        }
        Ok("write") => write_candidate(&exchange_path()),
        Ok("read") => read_exchange(&exchange_path()),
        phase => panic!("unknown rehearsal phase {phase:?}"),
    }
}

fn exchange_path() -> PathBuf {
    env::var_os("ISLANDCAST_REHEARSAL_EXCHANGE")
        .expect("set ISLANDCAST_REHEARSAL_EXCHANGE")
        .into()
}

fn write_candidate(exchange: &Path) {
    let data = exchange.join("data");
    fs::create_dir(&data).unwrap();
    fs::create_dir(data.join("Clipboard")).unwrap();
    for path in [CLIPS, WAL, DOWNLOADS, SETTINGS] {
        let source = Path::new(FIXTURES).join(Path::new(path).file_name().unwrap());
        fs::copy(source, data.join(path)).unwrap();
    }
    let schema = schemas(&data);
    fs::write(exchange.join("schema.json"), schema.to_string()).unwrap();

    let mut history = History::open(&data.join("Clipboard"), MILLIS).unwrap();
    let pending = history.search(PENDING, TypeFilter::All).unwrap().entries[0].id;
    let checkpoint: i64 = Connection::open(data.join(CLIPS))
        .unwrap()
        .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| row.get(0))
        .unwrap();
    assert_eq!(
        checkpoint, 0,
        "baseline WAL must be checkpointed before candidate writes"
    );
    history
        .toggle_pin(pending, MILLIS + 2_001)
        .unwrap()
        .unwrap();
    for (text, offset) in [(CANDIDATE, 2_002), (EXTRA, 2_003)] {
        let ids = history
            .create(
                Copy {
                    content: Captured::Text(text.into()),
                    source: None,
                },
                MILLIS + offset,
            )
            .unwrap();
        assert_eq!(ids.len(), 1);
        if text == CANDIDATE {
            history
                .toggle_pin(ids[0], MILLIS + offset)
                .unwrap()
                .unwrap();
        }
    }
    assert!(
        data.join(WAL).metadata().unwrap().len() > 32,
        "candidate writes must leave live WAL frames"
    );

    let mut store = Store::open(&data).unwrap();
    let mut queue = Queue::open(&mut store, QueueKind::Downloads, NOW + 2).unwrap();
    assert!(matches!(
        queue
            .enqueue(&mut store, JobKind::Audio, AUDIO, NOW + 2)
            .unwrap(),
        Enqueued::Added(1)
    ));
    drop(store);

    let settings_path = data.join(SETTINGS);
    let raw = fs::read_to_string(&settings_path).unwrap();
    let mut expected: Value = serde_json::from_str(&raw).unwrap();
    expected["favoriteApps"] = json!([APP, ADDED_APP]);
    fs::write(exchange.join("settings.json"), expected.to_string()).unwrap();
    let mut settings = Stored::from_json(&raw);
    settings.favorite_apps.push(ADDED_APP.into());
    fs::write(settings_path, settings.to_json()).unwrap();

    let bundle = exchange.join("format-2");
    fs::create_dir(&bundle).unwrap();
    assert_eq!(backup::compose(&data, &bundle, "rehearsal").unwrap(), 0);
    drop(history);
}

fn read_exchange(exchange: &Path) {
    let schema: Value =
        serde_json::from_slice(&fs::read(exchange.join("schema.json")).unwrap()).unwrap();
    let settings: Value =
        serde_json::from_slice(&fs::read(exchange.join("settings.json")).unwrap()).unwrap();
    read_data(&exchange.join("data"), &schema, &settings);

    let bundle = exchange.join("format-2");
    let manifest: Value =
        serde_json::from_slice(&fs::read(bundle.join("manifest.json")).unwrap()).unwrap();
    assert_eq!(manifest["format"], 2);
    assert!(!bundle.join(WAL).exists());
    assert_eq!(backup::validate(&bundle).unwrap(), 3);

    let scratch = tempfile::tempdir().unwrap();
    let copy = scratch.path().join("payload");
    let restored = scratch.path().join("restored");
    let empty = scratch.path().join("empty");
    for dir in [&copy, &copy.join("Clipboard"), &restored, &empty] {
        fs::create_dir(dir).unwrap();
    }
    for path in ["manifest.json", CLIPS, DOWNLOADS, SETTINGS] {
        fs::copy(bundle.join(path), copy.join(path)).unwrap();
    }
    // Restore can hard-link payload files, so the reader opens copies with its own store handles.
    backup::prepare_install(&copy, &empty, &restored).unwrap();
    read_data(&restored, &schema, &settings);
}

fn read_data(data: &Path, baseline_schema: &Value, expected_settings: &Value) {
    assert_eq!(
        &schemas(data),
        baseline_schema,
        "schema changed before reopen"
    );
    let mut history = History::open(&data.join("Clipboard"), MILLIS).unwrap();
    assert_eq!(history.storage(), Storage::Persistent);
    assert!(history.settings().index_text);
    history
        .set_settings(history.settings().clone(), MILLIS)
        .expect("indexed == true");

    let expected_order = [(EXTRA, 2_003), (CANDIDATE, 2_002), (PENDING, 1_001)]
        .into_iter()
        .map(|(text, offset)| (text.to_owned(), offset))
        .chain(
            (1..1_000)
                .rev()
                .map(|row| (format!("synthetic {row:04}"), row)),
        )
        .chain(std::iter::once((OLDEST.to_owned(), 0)));
    let retained = history.retained().unwrap();
    assert_eq!(retained.len(), 1_003, "missing or extra clipboard rows");
    for (entry, (text, offset)) in retained.iter().zip(expected_order) {
        assert_eq!(
            entry.content,
            Content::Text(text),
            "clipboard contents or recency changed"
        );
        assert_eq!(entry.copied_at, MILLIS + offset);
        assert!(entry.source.is_none());
    }
    let visible = history.list().unwrap().entries;
    assert_eq!(visible[0].content, Content::Text(PENDING.into()));
    assert_eq!(visible[0].pinned_at, Some(MILLIS + 2_001));
    assert_eq!(visible[1].content, Content::Text(CANDIDATE.into()));
    assert_eq!(visible[1].pinned_at, Some(MILLIS + 2_002));
    assert!(visible[2..].iter().all(|entry| entry.pinned_at.is_none()));
    assert!(
        !visible
            .iter()
            .any(|entry| entry.content == Content::Text(OLDEST.into()))
    );
    for marker in [OLDEST, PENDING, CANDIDATE] {
        let matches = history
            .indexed_search(marker, TypeFilter::All)
            .unwrap()
            .unwrap()
            .run()
            .unwrap()
            .entries;
        assert_eq!(matches.len(), 1, "indexed search for {marker}");
        assert_eq!(matches[0].content, Content::Text(marker.into()));
    }
    drop(history);

    let mut store = Store::open(data).unwrap();
    for (queue, expected) in [
        (
            QueueKind::Downloads,
            vec![
                (JobKind::Video, VIDEO, NOW, State::Waiting),
                (JobKind::Audio, AUDIO, NOW + 2, State::Waiting),
            ],
        ),
        (
            QueueKind::Distill,
            vec![(JobKind::Distill, ARTICLE, NOW, State::Held(None))],
        ),
    ] {
        let mut queue = Queue::open(&mut store, queue, NOW + 2).unwrap();
        assert!(queue.take_recovery_notice().is_none());
        let jobs = queue.list(&store).unwrap();
        assert_eq!(jobs.len(), expected.len());
        for (job, (kind, source, created, state)) in jobs.iter().zip(expected) {
            assert_eq!(
                (job.kind, job.source.as_str(), job.created, &job.state),
                (kind, source, created, &state)
            );
            assert_eq!(job.title, source);
            assert!(job.completed.is_none());
            assert_eq!(job.options, Default::default());
        }
    }
    drop(store);
    let raw = fs::read_to_string(data.join(SETTINGS)).unwrap();
    let settings = Stored::from_json(&raw);
    assert_eq!(
        &serde_json::from_str::<Value>(&raw).unwrap(),
        expected_settings
    );
    assert_eq!(
        &serde_json::from_str::<Value>(&settings.to_json()).unwrap(),
        expected_settings
    );
    assert_eq!(&schemas(data), baseline_schema, "schema changed on reopen");
}

fn schemas(data: &Path) -> Value {
    let mut schema = Vec::new();
    for path in [CLIPS, DOWNLOADS] {
        let db =
            Connection::open_with_flags(data.join(path), OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
        let mut query = db
            .prepare("SELECT type, name, tbl_name, sql FROM sqlite_schema ORDER BY type, name")
            .unwrap();
        let definitions: Vec<_> = query
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, Option<String>>(3)?,
                ))
            })
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        let user_version: i64 = db
            .pragma_query_value(None, "user_version", |row| row.get(0))
            .unwrap();
        let application_id: i64 = db
            .pragma_query_value(None, "application_id", |row| row.get(0))
            .unwrap();
        schema.push(json!([path, user_version, application_id, definitions]));
    }
    json!(schema)
}
