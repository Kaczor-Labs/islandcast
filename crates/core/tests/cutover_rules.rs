#[cfg(feature = "storage")]
use islandcast_core::downloads_extras::{
    Store,
    commands::Settings,
    queue::{JobKind, Outcome, Queue, QueueKind, State},
};
use islandcast_core::file_search::{Policy, Preferences, snapshot::Snapshot};
use islandcast_core::text_items::transfer::DeliveryGeneration;

#[test]
fn index_accepts_current_header_and_rejects_bad_sections() {
    let root = std::env::temp_dir();
    let policy = Policy::new(&Preferences::default(), root.clone());
    let fixture = tempfile::tempdir().unwrap();
    let path = fixture.path().join("index.bin");
    islandcast_core::file_search::snapshot::write(
        &path,
        &policy,
        std::slice::from_ref(&root),
        Default::default(),
        42,
    )
    .unwrap();
    let mut bytes = std::fs::read(path).unwrap();
    let snapshot = Snapshot::parse(bytes.as_slice(), &policy).unwrap();
    assert_eq!(snapshot.event(), 42);
    assert_eq!(snapshot.roots(), Some(vec![root]));
    bytes[44..48].copy_from_slice(&u32::MAX.to_le_bytes());
    assert!(Snapshot::parse(bytes.as_slice(), &policy).is_none());
}

#[cfg(feature = "storage")]
#[test]
fn queue_pump_saves_a_pending_outcome_before_reserving_the_next_run() {
    let folder = tempfile::tempdir().unwrap();
    let mut store = Store::open(folder.path()).unwrap();
    let settings = Settings::default();
    let mut queue = Queue::open(&mut store, QueueKind::Distill, 1).unwrap();
    queue
        .enqueue(
            &mut store,
            JobKind::Distill,
            "https://a.com https://b.com",
            1,
        )
        .unwrap();
    queue.release_distill(&mut store).unwrap();
    let run = queue.start(&mut store, &settings).unwrap().remove(0);
    let blocked =
        rusqlite::Connection::open(folder.path().join("downloads-extras.sqlite3")).unwrap();
    blocked.execute_batch("BEGIN IMMEDIATE").unwrap();
    assert!(
        queue
            .complete(&mut store, &run, Outcome::Saved("a.md".into()), 2)
            .is_err()
    );
    assert!(queue.pump(&mut store, &settings).is_err());
    blocked.execute_batch("ROLLBACK").unwrap();
    let next = queue.pump(&mut store, &settings).unwrap().runs.unwrap();
    assert_eq!(next[0].job.source, "https://b.com");
    let persisted = Store::open(folder.path()).unwrap();
    assert_eq!(
        queue.list(&persisted).unwrap()[0].state,
        State::Saved("a.md".into())
    );
}

#[test]
fn cancellation_and_a_new_action_invalidate_old_delivery() {
    let delivery = DeliveryGeneration::default();
    let first = delivery.begin();
    assert!(delivery.is_current(first));
    let next = delivery.begin();
    assert!(!delivery.is_current(first));
    assert!(delivery.is_current(next));
    delivery.cancel();
    assert!(!delivery.is_current(next));
}
