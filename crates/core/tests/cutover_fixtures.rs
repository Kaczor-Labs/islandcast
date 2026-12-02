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

#[test]
fn legacy_clipboard_purges_a_disk_only_match_and_retries_a_busy_wal_after_reopen() {
    let fixtures = Path::new(FIXTURES);
    let working = tempfile::tempdir().unwrap();
    for file in [CLIPBOARD, WAL] {
        fs::copy(fixtures.join(file), working.path().join(file)).unwrap();
    }
    let now = NOW * 1_000;
    let mut history = History::open(working.path(), now).unwrap();
    let oldest = Content::Text(OLDEST.into());
    assert!(
        !history
            .list()
            .unwrap()
            .entries
            .iter()
            .any(|entry| entry.content == oldest)
    );
    assert!(
        history
            .retained()
            .unwrap()
            .iter()
            .any(|entry| entry.content == oldest)
    );

    let reader = Connection::open(working.path().join(CLIPBOARD)).unwrap();
    reader
        .execute_batch("BEGIN; SELECT count(*) FROM items;")
        .unwrap();
    assert!(!history.purge_secret(OLDEST).unwrap());
    drop(history);

    let reopened = History::open(working.path(), now).unwrap();
    assert_eq!(reopened.storage(), Storage::Persistent);
    assert!(!reopened.retry_secret_checkpoint().unwrap());
    drop(reader);
    assert!(reopened.retry_secret_checkpoint().unwrap());
    assert_eq!(
        reopened
            .indexed_search(OLDEST, TypeFilter::All)
            .unwrap()
            .unwrap()
            .run()
            .unwrap()
            .entries,
        []
    );
    assert_eq!(reopened.retained().unwrap().len(), ROWS - 1);
}

#[test]
fn format_2_restore_recovers_from_a_kill_on_each_side_of_the_swap() {
    if let Some(data) = std::env::var_os(RESTORE_TEST_DATA) {
        backup::install_pending(Path::new(&data), |replacement, live| {
            if std::env::var(RESTORE_TEST_PHASE).unwrap() == "after" {
                exchange_dirs(replacement, live)?;
            }
            println!("{RESTORE_TEST_BOUNDARY}");
            loop {
                std::thread::park();
            }
        })
        .unwrap();
        panic!("the child did not reach the swap");
    }

    let working = tempfile::tempdir().unwrap();
    let data = working.path().join("Islandcast");
    fs::create_dir(&data).unwrap();
    fs::write(data.join("settings.json"), "{}").unwrap();
    let listener = islandcast_core::transcription_server::Preferences {
        enabled: true,
        ..Default::default()
    };
    listener.save(&data).unwrap();
    let dictation = islandcast_core::dictation::Preferences {
        enabled: true,
        ..Default::default()
    };
    let dictation_path = data.join(islandcast_core::dictation::PREFERENCES_FILE);
    fs::write(&dictation_path, dictation.to_json()).unwrap();

    queue_fixture_restore(&data);

    kill_restore_at_boundary(&data, "before");
    assert_eq!(
        fs::read_to_string(data.join("settings.json")).unwrap(),
        "{}"
    );

    kill_restore_at_boundary(&data, "after");
    let never_swap = |_: &Path, _: &Path| panic!("restore was already installed");
    assert!(backup::install_pending(&data, never_swap).unwrap());
    assert!(!backup::install_pending(&data, never_swap).unwrap());
    read_clipboard(&data.join("Clipboard"));
    read_downloads(&data);
    read_settings(&data);
    assert_eq!(
        islandcast_core::transcription_server::Preferences::load(&data),
        listener
    );
    assert_eq!(
        islandcast_core::dictation::Preferences::from_json(
            &fs::read_to_string(dictation_path).unwrap()
        ),
        dictation
    );

    let previous: Vec<_> = fs::read_dir(working.path())
        .unwrap()
        .map(|entry| entry.unwrap())
        .filter(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .starts_with(backup::BEFORE_RESTORE_PREFIX)
        })
        .collect();
    assert_eq!(previous.len(), 1);
    assert_eq!(
        fs::read_to_string(previous[0].path().join("settings.json")).unwrap(),
        "{}"
    );
}

const PENDING_RESTORE: &str = ".islandcast-pending-restore";

#[test]
fn a_failed_restore_leaves_live_data_and_clears_the_pending_copy() {
    let working = tempfile::tempdir().unwrap();
    let data = working.path().join("Islandcast");
    fs::create_dir(&data).unwrap();
    let settings = data.join("settings.json");
    fs::write(&settings, "{}").unwrap();
    let pending = working.path().join(PENDING_RESTORE);

    queue_fixture_restore(&data);
    fs::remove_file(pending.join(backup::RESTORE_PAYLOAD).join("settings.json")).unwrap();
    let never_swap = |_: &Path, _: &Path| panic!("a damaged restore cannot swap");
    let error = backup::install_pending(&data, never_swap).unwrap_err();
    assert!(matches!(
        error.get_ref().and_then(|error| error.downcast_ref()),
        Some(backup::Error::Damaged)
    ));
    assert!(!pending.exists());
    assert!(!backup::install_pending(&data, never_swap).unwrap());
    assert_eq!(fs::read_to_string(&settings).unwrap(), "{}");

    queue_fixture_restore(&data);
    let error = backup::install_pending(&data, |_, _| Err(std::io::Error::other("swap failed")))
        .unwrap_err();
    assert_eq!(error.to_string(), "swap failed");
    assert!(!pending.exists());
    assert!(!backup::install_pending(&data, never_swap).unwrap());
    assert_eq!(fs::read_to_string(&settings).unwrap(), "{}");
}

#[test]
fn a_completed_restore_reports_success_and_retries_failed_cleanup() {
    let working = tempfile::tempdir().unwrap();
    let data = working.path().join("Islandcast");
    fs::create_dir(&data).unwrap();
    fs::write(data.join("settings.json"), "{}").unwrap();
    queue_fixture_restore(&data);

    let incomplete = data.join(backup::INCOMPLETE);
    assert!(
        backup::install_pending(&data, |replacement, live| {
            let marker = replacement.join(backup::INCOMPLETE);
            fs::remove_file(&marker)?;
            fs::create_dir(&marker)?;
            exchange_dirs(replacement, live)
        })
        .unwrap()
    );
    read_settings(&data);
    let pending = working.path().join(PENDING_RESTORE);
    assert!(pending.is_dir());

    fs::remove_dir(incomplete).unwrap();
    let never_swap = |_: &Path, _: &Path| panic!("restore was already installed");
    assert!(backup::install_pending(&data, never_swap).unwrap());
    assert!(!pending.exists());
    assert!(!backup::install_pending(&data, never_swap).unwrap());
}

fn queue_fixture_restore(data: &Path) {
    let stage = tempfile::Builder::new()
        .prefix(backup::STAGE_PREFIX)
        .tempdir_in(data.parent().unwrap())
        .unwrap();
    let bundle = stage.path().join(backup::RESTORE_PAYLOAD);
    fs::create_dir(&bundle).unwrap();
    for file in ["manifest.json", CLIPBOARD, DOWNLOADS, "settings.json"] {
        fs::copy(
            Path::new(FIXTURES).join("backup-format-2").join(file),
            bundle.join(file),
        )
        .unwrap();
    }
    backup::queue_restore(data, stage.path()).unwrap();
}

fn exchange_dirs(replacement: &Path, live: &Path) -> std::io::Result<()> {
    rustix::fs::renameat_with(
        rustix::fs::CWD,
        replacement,
        rustix::fs::CWD,
        live,
        rustix::fs::RenameFlags::EXCHANGE,
    )?;
    Ok(())
}

const RESTORE_TEST_DATA: &str = "ISLANDCAST_RESTORE_TEST_DATA";
const RESTORE_TEST_PHASE: &str = "ISLANDCAST_RESTORE_TEST_PHASE";
const RESTORE_TEST_BOUNDARY: &str = "restore swap boundary";

fn kill_restore_at_boundary(data: &Path, phase: &str) {
    use std::io::{BufRead, BufReader};
    use std::os::unix::process::ExitStatusExt as _;
    use std::process::{Command, Stdio};

    let mut child = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "format_2_restore_recovers_from_a_kill_on_each_side_of_the_swap",
            "--nocapture",
        ])
        .env(RESTORE_TEST_DATA, data)
        .env(RESTORE_TEST_PHASE, phase)
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let reached_boundary = BufReader::new(child.stdout.take().unwrap())
        .lines()
        .map_while(Result::ok)
        .any(|line| line.ends_with(RESTORE_TEST_BOUNDARY));
    let killed = child.kill();
    let status = child.wait().unwrap();
    assert!(
        reached_boundary,
        "restore exited {status} before the swap boundary"
    );
    killed.unwrap();
    assert_eq!(status.signal(), Some(9));
}
