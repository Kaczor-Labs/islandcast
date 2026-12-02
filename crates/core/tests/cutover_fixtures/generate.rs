use std::{env, path::PathBuf, process::Command, time::UNIX_EPOCH};

use islandcast_core::{
    archives::Fingerprint,
    clipboard::{Captured, Copy, Retention},
    downloads_extras::queue::Enqueued,
    launcher::stored::StoredShortcut,
};
use uuid::Uuid;

use super::*;

#[test]
#[ignore = "writes synthetic fixtures to a new directory"]
fn generate_baseline_fixtures() {
    let output = PathBuf::from(env::var_os("ISLANDCAST_FIXTURE_OUTPUT").expect("set output path"));
    fs::create_dir(&output).expect("fixture output must be a new directory");
    let source = tempfile::tempdir().unwrap();
    let data = source.path();

    let mut history = History::open(data, NOW * 1_000).unwrap();
    let mut settings = history.settings().clone();
    settings.retention = Retention::Forever;
    settings.index_text = true;
    history.set_settings(settings, NOW * 1_000).unwrap();

    let mut copy = |text, offset| {
        let row = Copy {
            content: Captured::Text(text),
            source: None,
        };
        assert_eq!(history.create(row, NOW * 1_000 + offset).unwrap().len(), 1);
    };
    copy(OLDEST.into(), 0);
    for row in 1..ROWS - 1 {
        copy(format!("synthetic {row:04}"), i64::try_from(row).unwrap());
    }
    let db = Connection::open(data.join(CLIPBOARD)).unwrap();
    let busy: i64 = db
        .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| row.get(0))
        .unwrap();
    assert_eq!(busy, 0, "bulk insert must be checkpointed");
    copy(PENDING.into(), i64::try_from(ROWS).unwrap());

    // Copy both files with the writer alive so SQLite cannot checkpoint on close.
    assert!(data.join(WAL).metadata().unwrap().len() > 32);
    for file in [CLIPBOARD, WAL] {
        fs::copy(data.join(file), output.join(file)).unwrap();
    }

    let mut store = Store::open(data).unwrap();
    for (queue, kind, source) in [
        (QueueKind::Downloads, JobKind::Video, DOWNLOAD),
        (QueueKind::Distill, JobKind::Distill, DISTILL),
    ] {
        let mut queue = Queue::open(&mut store, queue, NOW).unwrap();
        assert!(matches!(
            queue.enqueue(&mut store, kind, source, NOW).unwrap(),
            Enqueued::Added(1)
        ));
    }
    drop(store);
    fs::copy(data.join(DOWNLOADS), output.join(DOWNLOADS)).unwrap();

    let settings = Stored {
        favorite_apps: vec![APP.into()],
        launcher_aliases: [("command:clipboard-history".into(), ALIAS.into())].into(),
        launcher_shows_suggestions: Some(false),
        launcher_shortcut: Some(StoredShortcut { chord: None }),
        ..Stored::default()
    };
    let json = settings.to_json();
    fs::write(data.join(stored::FILE_NAME), &json).unwrap();
    fs::write(output.join(stored::FILE_NAME), &json).unwrap();

    let mut job = Job::new("synthetic.zip".into(), false);
    job.id = Uuid::parse_str("00000000-0000-4000-8000-000000000001").unwrap();
    job.needs_password = true;
    let stage = output.join(job.staging());
    fs::create_dir(&stage).unwrap();
    let staged_file = stage.join(STAGED_FILE);
    fs::write(&staged_file, STAGED_TEXT).unwrap();
    fs::File::options()
        .write(true)
        .open(&staged_file)
        .unwrap()
        .set_modified(UNIX_EPOCH + std::time::Duration::from_secs(NOW as u64))
        .unwrap();
    let status = Command::new("zip")
        .current_dir(stage)
        .args(["-q", "-X", "-Z", "store", "-P", "synthetic"])
        .arg(output.canonicalize().unwrap().join(&job.archive))
        .arg(STAGED_FILE)
        .env("TZ", "UTC")
        .env_remove("ZIPOPT")
        .status()
        .unwrap();
    assert!(status.success(), "zip fixture creation failed");

    job.stopped = Some(Fingerprint {
        size: output.join(&job.archive).metadata().unwrap().len(),
        stopped_at: NOW as u64,
    });
    fs::write(output.join(JOURNAL), Job::encode(&[job]).unwrap()).unwrap();

    // Core creates an empty thumbnail directory that carries no backup data.
    fs::remove_dir(data.join("images/.thumbnails")).unwrap();
    fs::remove_dir(data.join("images")).unwrap();
    let bundle = output.join("backup-format-2");
    fs::create_dir(&bundle).unwrap();
    assert_eq!(backup::compose(data, &bundle, "0.1.0").unwrap(), 0);
    drop(history);

    #[cfg(target_os = "macos")]
    {
        // Match the GPUI backup adapter's AppleArchive envelope.
        let archive = fs::File::create(output.join("backup-format-2.islandcast")).unwrap();
        let status = Command::new("/usr/bin/aa")
            .args(["archive", "-a", "lzfse", "-exclude-field", "all"])
            .args(["-include-field", "typ,pat,dat,mod,mtm", "-d"])
            .arg(bundle)
            .stdout(archive)
            .status()
            .unwrap();
        assert!(status.success(), "AppleArchive fixture creation failed");
    }
}
