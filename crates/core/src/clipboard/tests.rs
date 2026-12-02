// Ported from Tinycast ea30b309809b1337a7716c4239a28a119d831fc5 (AGPL-3.0-or-later).
// Tests/ClipboardTests.swift and Tests/PasteboardTests.swift.

use std::cell::Cell;
use std::fs;
use std::path::PathBuf;
use std::time::Duration;

use super::*;

const DAY: i64 = 86_400_000;

#[derive(Default)]
struct FakeBoard {
    version: i64,
    source: Option<String>,
    clips: Vec<Vec<(Format, Option<Vec<u8>>)>>,
    reads: Cell<usize>,
    writes: Vec<(BoardWrite, WriteOrigin)>,
    fail_write: Option<BoardError>,
}

impl FakeBoard {
    fn copy(&mut self, formats: &[(Format, &str)]) {
        self.version += 1;
        self.clips = vec![
            formats
                .iter()
                .map(|(format, data)| (*format, Some(data.as_bytes().to_vec())))
                .collect(),
        ];
    }

    fn fixture(&mut self, items: Vec<Vec<(Format, Option<Vec<u8>>)>>) {
        self.version += 1;
        self.clips = items;
    }
}

impl Board for FakeBoard {
    fn version(&self) -> i64 {
        self.version
    }
    fn items(&self) -> Vec<BoardItem> {
        self.reads.set(self.reads.get() + 1);
        self.clips
            .iter()
            .map(|item| BoardItem {
                flavors: item
                    .iter()
                    .map(|(format, _)| Flavor {
                        name: format!("{format:?}"),
                        format: *format,
                    })
                    .collect(),
            })
            .collect()
    }
    fn text(&self, index: usize, flavor: &Flavor) -> Option<String> {
        String::from_utf8(self.data(index, flavor)?).ok()
    }
    fn data(&self, index: usize, flavor: &Flavor) -> Option<Vec<u8>> {
        self.reads.set(self.reads.get() + 1);
        self.clips
            .get(index)?
            .iter()
            .find(|(format, _)| format == &flavor.format)?
            .1
            .clone()
    }
    fn rich_text(&self, index: usize, flavor: &Flavor, limit: Option<usize>) -> Option<String> {
        self.text(index, flavor)
            .filter(|text| limit.is_none_or(|limit| text.len() <= limit))
    }
    fn source(&self) -> Option<String> {
        self.source.clone()
    }
    fn media_filename(&self, name: &str) -> bool {
        name.ends_with(".png") || name.ends_with(".pdf")
    }
    fn write(&mut self, value: &BoardWrite, origin: WriteOrigin) -> Result<i64, BoardError> {
        if let Some(error) = self.fail_write.take() {
            if let BoardError::WriteChanged(version) = error {
                self.version = version;
                self.clips.clear();
            }
            return Err(error);
        }
        self.writes.push((value.clone(), origin));
        match value {
            BoardWrite::Text(text) => self.copy(&[(Format::PlainText, text)]),
            BoardWrite::Link { url, .. } => self.copy(&[(Format::PlainText, url)]),
            _ => self.version += 1,
        }
        if origin == WriteOrigin::Internal
            && let Some(item) = self.clips.first_mut()
        {
            item.push((Format::Internal, Some(Vec::new())));
        }
        Ok(self.version)
    }
}

fn captured(content: Captured) -> Copy {
    Copy {
        content,
        source: Some("example.editor".into()),
    }
}

fn add(history: &mut History, text: &str, now: i64) -> EntryId {
    history
        .create(captured(Captured::Text(text.to_owned())), now)
        .expect("insert fixture")[0]
}

#[test]
fn placeholder_history_follows_reuse_order_and_respects_the_history_switch()
-> Result<(), HistoryError> {
    let temp = tempfile::tempdir()?;
    let mut history = History::open(temp.path(), 0)?;
    let first = add(&mut history, "first", 1);
    add(&mut history, "second", 2);
    history.promote(first, 2)?;
    assert_eq!(history.recent_text_for_expansion()?, ["first", "second"]);
    let mut settings = history.settings().clone();
    settings.history_enabled = false;
    history.set_settings(settings, 3)?;
    assert!(history.recent_text_for_expansion()?.is_empty());
    Ok(())
}

#[test]
fn unreadable_preferences_do_not_enable_history_with_default_exclusions() -> Result<(), HistoryError>
{
    let temp = tempfile::tempdir()?;
    drop(History::open(temp.path(), 0)?);
    let db = rusqlite::Connection::open(temp.path().join("clipboard.sqlite3"))?;
    db.execute("INSERT INTO preferences VALUES (1, 'unreadable JSON')", [])?;
    assert!(matches!(
        History::open(temp.path(), 0),
        Err(HistoryError::Settings(_))
    ));
    Ok(())
}

#[test]
fn borrowing_ignores_the_selection_and_restore_but_captures_a_newer_copy()
-> Result<(), HistoryError> {
    let temp = tempfile::tempdir()?;
    let mut history = History::open(temp.path(), 0)?;
    let mut board = FakeBoard::default();
    let environment = CaptureEnvironment::default();
    history.capture().start(&board);
    board.copy(&[(Format::PlainText, "original")]);
    history.prepare_write(&mut board, &environment, 1)?;

    history.capture().begin_borrow();
    board.copy(&[(Format::PlainText, "borrowed selection")]);
    history.poll(&mut board, &environment, 2)?;
    board.copy(&[(Format::PlainText, "original")]);
    history.capture().end_borrow(&board, Some(board.version()));
    history.poll(&mut board, &environment, 3)?;
    assert_eq!(history.recent_text_for_expansion()?, ["original"]);

    history.capture().begin_borrow();
    let previous = board.version();
    board.copy(&[(Format::PlainText, "new user copy")]);
    history.poll(&mut board, &environment, 4)?;
    history.capture().end_borrow(&board, Some(previous));
    history.poll(&mut board, &environment, 5)?;
    assert_eq!(
        history.recent_text_for_expansion()?,
        ["new user copy", "original"]
    );
    Ok(())
}

fn image(history: &mut History, now: i64) -> Entry {
    let ids = history
        .create(
            captured(Captured::Image {
                bytes: b"image-fixture".to_vec(),
                format: Format::Png,
            }),
            now,
        )
        .expect("insert image fixture");
    history
        .entry(ids[0])
        .expect("read row")
        .expect("image exists")
}

#[test]
fn pin_order_and_preferred_landing_survive_a_reopen() -> Result<(), HistoryError> {
    let temp = tempfile::tempdir()?;
    let mut store = History::open(temp.path(), 0)?;
    let first = add(&mut store, "new project", 1);
    let next = add(&mut store, "project tasks", 2);
    let link = add(&mut store, "https://example.com/project", 3);
    store.toggle_pin(next, 4)?;
    store.toggle_pin(first, 4)?;
    store.promote(next, 7)?;
    assert_eq!(store.list()?.landing, Some(link));
    assert_eq!(
        store.search("PROJECT", TypeFilter::All)?.landing,
        Some(next)
    );
    assert_eq!(
        store
            .search("project", TypeFilter::Text)?
            .pin(0)
            .map(|row| row.id),
        Some(next)
    );
    assert_eq!(
        store
            .search("project", TypeFilter::Text)?
            .pin(1)
            .map(|row| row.id),
        Some(first)
    );
    assert_eq!(
        store.search("project", TypeFilter::Link)?.entries[0].id,
        link
    );
    let reopened = History::open(temp.path(), 8)?;
    assert_eq!(
        reopened.list()?.pin(0).map(|row| (row.id, row.copied_at)),
        Some((next, 2))
    );
    drop(reopened);
    store.toggle_pin(next, 9)?;
    assert_eq!(store.list()?.landing, Some(next));
    assert_eq!(store.entry(next)?.map(|row| row.copied_at), Some(9));
    Ok(())
}

#[test]
fn skips_consecutive_duplicates_but_preserves_file_order_and_repeated_batches()
-> Result<(), HistoryError> {
    let temp = tempfile::tempdir()?;
    let mut store = History::open(temp.path(), 0)?;
    add(&mut store, "alpha", 1);
    assert!(
        store
            .create(captured(Captured::Text("alpha".into())), 2)?
            .is_empty()
    );
    assert_eq!(store.list()?.entries[0].copied_at, 1);
    add(&mut store, "beta", 3);
    add(&mut store, "alpha", 4);
    let files = vec![PathBuf::from("/examples/a"), PathBuf::from("/examples/b")];
    let ids = store.create(captured(Captured::Files(files.clone())), 5)?;
    assert_eq!(
        store.list()?.entries[..2]
            .iter()
            .map(|row| row.id)
            .collect::<Vec<_>>(),
        ids
    );
    assert_eq!(
        store
            .create(captured(Captured::Files(files.clone())), 6)?
            .len(),
        2
    );
    assert!(
        store
            .create(captured(Captured::Files(vec![files[0].clone()])), 7)?
            .is_empty()
    );
    Ok(())
}

#[test]
fn retention_respects_pins_and_clear_preserves_them() -> Result<(), HistoryError> {
    let temp = tempfile::tempdir()?;
    let mut store = History::open(temp.path(), 0)?;
    let pin = add(&mut store, "pinned", 1);
    add(&mut store, "expired", 2);
    let boundary = add(&mut store, "on boundary", 3);
    store.toggle_pin(pin, 3)?;
    store.set_settings(
        Settings {
            retention: Retention::Day,
            ..Settings::default()
        },
        DAY + 3,
    )?;
    assert_eq!(
        store
            .retained()?
            .iter()
            .map(|row| row.id)
            .collect::<Vec<_>>(),
        [boundary, pin]
    );
    store.clear()?;
    assert_eq!(
        History::open(temp.path(), DAY * 20)?.list()?.entries[0].id,
        pin
    );
    Ok(())
}

// Ported from Tinycast Tests/PasteSequenceTests.swift at ea30b309809b1337a7716c4239a28a119d831fc5.
#[test]
fn sequential_paste_freezes_recency_and_restarts_after_a_copy_or_timeout()
-> Result<(), HistoryError> {
    let temp = tempfile::tempdir()?;
    let mut store = History::open(temp.path(), 0)?;
    let oldest = add(&mut store, "oldest", 1);
    let middle = add(&mut store, "middle", 2);
    let newest = add(&mut store, "newest", 3);
    assert!(PasteSequence::new(Vec::new(), 1, 0).next_id().is_none());
    let mut sequence = PasteSequence::new(store.newest_ids()?, 1, 0);
    assert_eq!(sequence.next_id(), Some(newest));
    sequence.record_paste(2, 250);
    assert!(sequence.is_settling(499));
    assert!(!sequence.is_settling(500));
    assert!(sequence.continues(2, 60_249));
    assert!(!sequence.continues(2, 60_250));
    assert!(!sequence.continues(3, 500));

    add(&mut store, "a new copy", 4);
    store.promote(oldest, 5)?;
    store.delete(middle)?;
    let remaining: Vec<_> = std::iter::from_fn(|| sequence.next_id())
        .filter(|&id| store.entry(id).unwrap().is_some())
        .collect();
    assert_eq!(remaining, [oldest]);
    assert_eq!(sequence.next_id(), None);
    Ok(())
}

#[test]
fn clearing_in_settings_keeps_pins_even_while_history_is_off() -> Result<(), HistoryError> {
    let temp = tempfile::tempdir()?;
    let mut store = History::open(temp.path(), 0)?;
    let pin = add(&mut store, "pinned", 1);
    store.toggle_pin(pin, 2)?;
    let unpinned = add(&mut store, "unpinned", 3);
    let disabled = Settings {
        history_enabled: false,
        ..Settings::default()
    };
    store.set_settings(disabled, 4)?;
    let job = store.prepare_clear()?;
    std::thread::spawn(|| job.run())
        .join()
        .expect("clear worker")?;
    store.finish_clear()?;
    assert_eq!(store.storage(), Storage::Disabled);
    store.set_settings(Settings::default(), 5)?;
    assert_eq!(store.entry(pin)?.and_then(|entry| entry.pinned_at), Some(2));
    assert!(store.entry(unpinned)?.is_none());
    Ok(())
}

#[test]
fn disk_trigram_search_reaches_older_rows_and_filters_after_its_limit() -> Result<(), HistoryError>
{
    let temp = tempfile::tempdir()?;
    let mut store = History::open(temp.path(), 0)?;
    let old = add(&mut store, "old unique word", 0);
    for n in 1..=1_001 {
        add(&mut store, &format!("plain common word {n}"), n);
    }
    assert_eq!(store.list()?.entries.len(), 1_000);
    assert!(store.search("ol", TypeFilter::All)?.entries.is_empty());
    assert_eq!(store.search("OLD", TypeFilter::All)?.entries[0].id, old);
    assert_eq!(
        store.search("common word", TypeFilter::All)?.entries.len(),
        200
    );
    let shortcut = store.toggle_pin(old, 1_002)?.expect("pinned disk-only hit");
    assert_eq!(store.search("ol", TypeFilter::All)?.pin(0), Some(&shortcut));
    assert_eq!(
        store
            .edit(old, "edited word")?
            .expect("edit existing pin")
            .id,
        old
    );
    assert!(store.search("unique", TypeFilter::All)?.entries.is_empty());
    assert_eq!(store.retained()?.len(), 1_002);
    store.clear()?;
    assert_eq!(
        store.retained()?,
        [store.entry(old)?.expect("pin survived disk clear")]
    );
    Ok(())
}

#[test]
fn cleans_owned_blobs_and_derivatives_without_touching_referenced_files() -> Result<(), HistoryError>
{
    let temp = tempfile::tempdir()?;
    let mut store = History::open(temp.path(), 0)?;
    let recorded = image(&mut store, 1);
    let Content::Image(blob) = recorded.content else {
        panic!("expected an image");
    };
    let copies = store.thumbnails()?;
    let name = blob.file_name().expect("owned filename").to_string_lossy();
    for edge in [256, 1_080] {
        fs::write(copies.join(format!("{name}-{edge}.png")), b"preview")?;
    }
    let external = temp.path().join("keep.txt");
    fs::write(&external, b"example document")?;
    store.create(captured(Captured::Files(vec![external.clone()])), 2)?;
    store.clear()?;
    assert!(!blob.exists());
    assert_eq!(fs::read_dir(copies)?.count(), 0);
    assert!(external.is_file());
    Ok(())
}

#[test]
fn corrupt_disk_rebuilds_and_unwritable_location_falls_back_to_session() -> Result<(), HistoryError>
{
    let temp = tempfile::tempdir()?;
    let blocked = temp.path().join("already-a-file");
    fs::write(&blocked, b"unrelated file")?;
    let mut session = History::open(&blocked, 0)?;
    assert_eq!(session.storage(), Storage::Session);
    add(&mut session, "live data", 1);
    assert_eq!(session.list()?.entries.len(), 1);
    assert_eq!(fs::read(&blocked)?, b"unrelated file");
    Ok(())
}

/// Overwrites the root page of each named table, as a damaged disk would, and returns where.
fn damage(
    folder: &std::path::Path,
    tables: &[&str],
) -> Result<Vec<std::ops::Range<usize>>, HistoryError> {
    let path = folder.join("clipboard.sqlite3");
    let db = rusqlite::Connection::open(&path)?;
    let size: i64 = db.query_row("PRAGMA page_size", [], |row| row.get(0))?;
    let mut pages = Vec::new();
    for table in tables {
        let page: i64 = db.query_row(
            "SELECT rootpage FROM sqlite_master WHERE name = ?1",
            [table],
            |row| row.get(0),
        )?;
        pages.push(page);
    }
    drop(db);
    let mut bytes = fs::read(&path)?;
    let at = |page: i64| usize::try_from(page * size).expect("a page offset");
    let ranges: Vec<_> = pages
        .into_iter()
        .map(|page| at(page - 1)..at(page))
        .collect();
    for range in &ranges {
        bytes[range.clone()].fill(0xFF);
    }
    fs::write(&path, bytes)?;
    Ok(ranges)
}

#[test]
fn a_damaged_store_is_rebuilt_with_the_saved_exclusions_or_left_alone() -> Result<(), HistoryError>
{
    let folder = tempfile::tempdir()?;
    let mut history = History::open(folder.path(), 0)?;
    let mut settings = history.settings().clone();
    settings.excluded_apps.insert("com.example.vault".into());
    history.set_settings(settings, 1)?;
    drop(history);
    damage(folder.path(), &["pending_secret_checkpoint"])?;
    let rebuilt = History::open(folder.path(), 2)?;
    assert_eq!(rebuilt.storage(), Storage::Persistent);
    assert!(
        rebuilt
            .settings()
            .excluded_apps
            .contains("com.example.vault")
    );
    drop(rebuilt);

    let damaged = damage(folder.path(), &["preferences", "pending_secret_checkpoint"])?;
    let closed = History::open(folder.path(), 3)?;
    assert_eq!(closed.storage(), Storage::Unavailable);
    assert!(!closed.settings().history_enabled);
    let kept = fs::read(folder.path().join("clipboard.sqlite3"))?;
    assert!(
        damaged
            .into_iter()
            .all(|range| kept[range].iter().all(|byte| *byte == 0xFF))
    );
    Ok(())
}

#[test]
fn a_store_that_cannot_open_keeps_the_saved_exclusions_or_records_nothing()
-> Result<(), HistoryError> {
    let folder = tempfile::tempdir()?;
    let mut history = History::open(folder.path(), 0)?;
    let mut settings = history.settings().clone();
    settings.excluded_apps.insert("com.example.vault".into());
    history.set_settings(settings, 1)?;
    drop(history);
    // The store cannot open its image folder, but its database can still be read.
    let images = folder.path().join("images");
    fs::remove_dir_all(&images)?;
    fs::write(&images, b"in the way")?;
    let session = History::open(folder.path(), 2)?;
    assert_eq!(session.storage(), Storage::Session);
    assert!(
        session
            .settings()
            .excluded_apps
            .contains("com.example.vault")
    );

    // A saved database that cannot be read either: the session records nothing, and its
    // changes never write defaults over what was saved.
    fs::write(folder.path().join("clipboard.sqlite3"), b"unreadable")?;
    let mut closed = History::open(folder.path(), 3)?;
    assert_eq!(closed.storage(), Storage::Unavailable);
    assert!(!closed.settings().history_enabled);
    let mut settings = closed.settings().clone();
    settings.history_enabled = true;
    closed.set_settings(settings, 4)?;
    assert!(!closed.settings().history_enabled);
    assert_eq!(
        fs::read(folder.path().join("clipboard.sqlite3"))?,
        b"unreadable"
    );
    Ok(())
}

#[test]
fn command_visibility_and_reopening_keep_the_users_preferences() -> Result<(), HistoryError> {
    let folder = tempfile::tempdir()?;
    let mut store = History::open(folder.path(), 0)?;
    let id = add(&mut store, "persist", 1);
    let mut settings = store.settings().clone();
    assert!(settings.command_visible(Command::History));
    assert!(settings.switches.is_empty());
    settings.history_enabled = false;
    settings.excluded_apps.clear();
    settings.links.extra = "tracking".into();
    settings.switches.insert(Switch::CopyPath);
    settings.commands.insert(
        Command::CopyPath,
        CommandSettings {
            alias: String::new(),
            shortcut: Some(Shortcut {
                key_code: 3,
                modifiers: 7,
            }),
            show_in_launcher: false,
        },
    );
    store.set_settings(settings, 2)?;
    assert_eq!(store.storage(), Storage::Disabled);
    assert!(matches!(store.list(), Err(HistoryError::Disabled)));
    let mut reopened = History::open(folder.path(), 3)?;
    assert!(reopened.settings().excluded_apps.is_empty());
    assert_eq!(reopened.settings().links.extra, "tracking");
    assert!(reopened.settings().command_enabled(Command::CopyPath));
    assert!(!reopened.settings().command_visible(Command::CopyPath));
    assert!(reopened.settings().shortcut(Command::CopyPath).is_some());
    let mut settings = reopened.settings().clone();
    settings.history_enabled = true;
    reopened.set_settings(settings, 4)?;
    assert_eq!(reopened.list()?.landing, Some(id));
    Ok(())
}

#[test]
fn unchanged_or_excluded_copies_never_read_payloads() -> Result<(), HistoryError> {
    let temp = tempfile::tempdir()?;
    let mut history = History::open(temp.path(), 0)?;
    let mut board = FakeBoard::default();
    let environment = CaptureEnvironment::default();
    board.copy(&[(Format::PlainText, "existing")]);
    history.capture().start(&board);
    history.poll(&mut board, &environment, 1)?;
    assert_eq!(board.reads.get(), 0);
    board.copy(&[(Format::PlainText, "sensitive"), (Format::Sensitive, "")]);
    history.poll(&mut board, &environment, 2)?;
    assert_eq!(board.reads.get(), 1);
    board.source = Some("com.apple.Passwords".into());
    board.copy(&[(Format::PlainText, "excluded")]);
    history.poll(&mut board, &environment, 3)?;
    assert_eq!(board.reads.get(), 2);
    board.source = None;
    board.copy(&[(Format::PlainText, "internal"), (Format::Internal, "")]);
    history.poll(&mut board, &environment, 4)?;
    assert_eq!(board.reads.get(), 3);
    history.capture().stop();
    board.copy(&[(Format::PlainText, "inactive")]);
    history.capture().start(&board);
    history.poll(&mut board, &environment, 5)?;
    assert_eq!(board.reads.get(), 3);
    assert!(history.list()?.entries.is_empty());
    Ok(())
}

#[test]
fn session_wake_captures_only_the_latest_copy_after_suspension() -> Result<(), HistoryError> {
    let temp = tempfile::tempdir()?;
    let mut history = History::open(temp.path(), 0)?;
    let mut board = FakeBoard::default();
    let environment = CaptureEnvironment::default();
    let baseline = board.version();
    history.capture().start(&board);
    let old_image = history.capture().image_ticket();

    history.capture().suspend();
    board.copy(&[(Format::PlainText, "first")]);
    board.copy(&[(Format::PlainText, "latest")]);
    history.poll(&mut board, &environment, 1)?;
    assert_eq!(board.reads.get(), 0);
    assert!(!history.capture().accepts_image(old_image));

    assert_eq!(history.capture().resume(), Some(baseline));
    history.poll(&mut board, &environment, 2)?;
    history.poll(&mut board, &environment, 3)?;
    let entries = history.list()?.entries;
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].content, Content::Text("latest".into()));
    assert!(!history.capture().accepts_image(old_image));
    Ok(())
}

#[test]
fn file_capture_ignores_scratch_and_preserves_eligible_slots() -> Result<(), HistoryError> {
    let temp = tempfile::tempdir()?;
    let mut history = History::open(&temp.path().join("store"), 0)?;
    let scratch = temp.path().join("scratch");
    fs::create_dir(&scratch)?;
    fs::write(scratch.join("volatile.png"), [])?;
    let kept: Vec<_> = (0..35)
        .map(|index| temp.path().join(format!("{index}.txt")))
        .collect();
    for path in &kept {
        fs::write(path, [])?;
    }
    let mut board = FakeBoard::default();
    history.capture().start(&board);
    board.fixture(
        std::iter::once(scratch.join("volatile.png"))
            .chain(kept.iter().cloned())
            .map(|path| {
                vec![
                    (
                        Format::FileUrl,
                        Some(path.to_string_lossy().as_bytes().to_vec()),
                    ),
                    (Format::PlainText, Some(b"an incidental name".to_vec())),
                ]
            })
            .collect(),
    );
    history.poll(
        &mut board,
        &CaptureEnvironment {
            volatile_roots: vec![scratch.canonicalize()?],
            containers: None,
        },
        1,
    )?;
    let file_rows = history.list()?.entries;
    assert_eq!(file_rows.len(), 32);
    for (row, path) in file_rows.iter().zip(&kept) {
        assert_eq!(&row.content, &Content::File(path.clone()));
    }
    Ok(())
}

#[test]
fn captures_images_before_rich_text_and_rejects_an_oversized_plain_copy_as_a_whole()
-> Result<(), HistoryError> {
    let temp = tempfile::tempdir()?;
    let mut history = History::open(temp.path(), 0)?;
    let mut board = FakeBoard::default();
    let env = CaptureEnvironment::default();
    history.capture().start(&board);
    board.copy(&[
        (Format::PlainText, "   "),
        (Format::Tiff, "tiff"),
        (Format::Png, "png"),
        (Format::Rtf, "text"),
    ]);
    assert_eq!(
        history
            .poll(&mut board, &env, 1)?
            .expect("encoded work")
            .format,
        Format::Png
    );
    board.copy(&[
        (Format::PlainText, &"a".repeat(MAX_TEXT_LENGTH + 1)),
        (Format::Png, "png"),
    ]);
    assert!(history.poll(&mut board, &env, 2)?.is_none());
    board.copy(&[(Format::Html, &"a".repeat(256 * 1_024 + 1))]);
    assert!(history.poll(&mut board, &env, 3)?.is_none());
    assert!(history.list()?.entries.is_empty());
    board.copy(&[
        (Format::Html, "html fallback"),
        (Format::Rtf, "  plain form  "),
    ]);
    history.poll(&mut board, &env, 4)?;
    assert_eq!(
        history.list()?.entries[0].content,
        Content::Text("  plain form  ".into())
    );
    Ok(())
}

#[test]
fn secret_prompt_discards_prompt_copies_and_retires_pending_images() -> Result<(), HistoryError> {
    let temp = tempfile::tempdir()?;
    let mut history = History::open(temp.path(), 0)?;
    let mut board = FakeBoard::default();
    let env = CaptureEnvironment::default();
    let old_pin = add(&mut history, "test-passphrase-ñ", 1);
    history.toggle_pin(old_pin, 1)?;
    history.capture().start(&board);
    board.copy(&[(Format::Png, "in-flight")]);
    let pending = history.poll(&mut board, &env, 2)?.expect("pending image");
    history.begin_secret_prompt();
    board.copy(&[(Format::PlainText, "test-passphrase-ñ")]);
    assert!(history.poll(&mut board, &env, 3)?.is_none());
    assert!(history.finish_image(pending, b"raw".to_vec(), 3)?.is_none());
    assert!(history.end_secret_prompt(&board, None)?);
    history.poll(&mut board, &env, 4)?;
    assert_eq!(history.list()?.entries.len(), 1);
    assert!(history.end_secret_prompt(&board, Some("test-passphrase-ñ"))?);
    assert!(history.list()?.entries.is_empty());
    Ok(())
}

#[test]
fn secret_prompt_retires_recognition_claimed_before_it_opened() -> Result<(), HistoryError> {
    let temp = tempfile::tempdir()?;
    let mut history = History::open(temp.path(), 0)?;
    history.set_settings(
        Settings {
            index_text: true,
            ..Settings::default()
        },
        0,
    )?;
    let photo = image(&mut history, 1);
    let mut queue = OcrQueue::default();
    let idle = Duration::from_secs(2);
    let kind = |_: &std::path::Path| FileKind::Other;
    let old = queue.next(&history, 2, idle, kind)?.expect("pending OCR");
    assert_eq!(old.entry, photo.id);

    history.begin_secret_prompt();
    assert!(!queue.has_work(&history));
    assert!(queue.next(&history, 3, idle, kind)?.is_none());
    history.end_secret_prompt(&FakeBoard::default(), None)?;
    assert!(queue.next(&history, 4, idle, kind)?.is_none());
    let before_deadline = old.deadline - 1;
    assert!(queue.next(&history, before_deadline, idle, kind)?.is_none());
    queue.finish(
        &mut history,
        old,
        OcrResult::Text("stale OCR".into()),
        before_deadline,
    )?;
    assert_eq!(history.search("stale OCR", TypeFilter::Image)?.entries, []);

    let fresh = queue
        .next(&history, before_deadline + 1, idle, kind)?
        .expect("fresh OCR");
    queue.finish(
        &mut history,
        fresh,
        OcrResult::Text("fresh OCR".into()),
        before_deadline + 2,
    )?;
    assert_eq!(
        history.search("fresh OCR", TypeFilter::Image)?.entries[0].id,
        photo.id
    );
    Ok(())
}

#[test]
fn secret_prompt_releases_an_ocr_job_with_a_lost_result() -> Result<(), HistoryError> {
    let temp = tempfile::tempdir()?;
    let mut history = History::open(temp.path(), 0)?;
    history.set_settings(
        Settings {
            index_text: true,
            ..Settings::default()
        },
        0,
    )?;
    let photo = image(&mut history, 1);
    let mut queue = OcrQueue::default();
    let idle = Duration::from_secs(2);
    let kind = |_: &std::path::Path| FileKind::Other;
    let lost = queue.next(&history, 2, idle, kind)?.expect("pending OCR");
    history.begin_secret_prompt();
    history.end_secret_prompt(&FakeBoard::default(), None)?;

    let now = lost.deadline + DAY;
    let fresh = queue
        .next(&history, now, idle, kind)?
        .expect("the expired job must free its slot without delaying a retry");
    assert_eq!(fresh.entry, photo.id);
    queue.finish(&mut history, lost, OcrResult::Text("stale OCR".into()), now)?;
    queue.finish(
        &mut history,
        fresh,
        OcrResult::Text("fresh OCR".into()),
        now,
    )?;
    assert_eq!(history.search("stale OCR", TypeFilter::Image)?.entries, []);
    assert_eq!(
        history.search("fresh OCR", TypeFilter::Image)?.entries[0].id,
        photo.id
    );
    Ok(())
}

#[test]
fn a_secret_that_cannot_be_deleted_is_reported_not_left_for_the_checkpoint()
-> Result<(), HistoryError> {
    let temp = tempfile::tempdir()?;
    let mut store = History::open(temp.path(), 0)?;
    add(&mut store, "test-passphrase", 1);
    let mut writer = rusqlite::Connection::open(temp.path().join("clipboard.sqlite3"))?;
    let lock = writer.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    assert!(matches!(
        store.purge_secret("test-passphrase"),
        Err(HistoryError::SecretKept)
    ));
    drop(lock);
    assert_eq!(store.retained()?.len(), 1);
    assert!(store.purge_secret("test-passphrase")?);
    assert!(store.retained()?.is_empty());
    Ok(())
}

#[test]
fn exact_secret_purge_reaches_disk_and_retries_a_blocked_wal() -> Result<(), HistoryError> {
    let temp = tempfile::tempdir()?;
    let mut store = History::open(temp.path(), 0)?;
    let secret = "test-passphrase-ñ";
    let pin = add(&mut store, secret, 1);
    store.toggle_pin(pin, 2)?;
    for ending in ["\r\n", "\r", "\n"] {
        add(&mut store, &format!("{secret}{ending}"), 3);
    }
    for text in [
        "Test-passphrase-ñ",
        "test-passphrase-n\u{303}",
        "test-passphrase-ñ\n\n",
    ] {
        add(&mut store, text, 4);
    }
    let mut reader = rusqlite::Connection::open(temp.path().join("clipboard.sqlite3"))?;
    let snapshot = reader.transaction()?;
    assert_eq!(
        snapshot.query_row("SELECT count(*) FROM items", [], |row| row.get::<_, i64>(0))?,
        7
    );
    assert!(!store.purge_secret(&format!("{secret}\r\n"))?);
    assert_eq!(store.retained()?.len(), 3);
    drop(snapshot);
    drop(store);
    drop(reader);
    let reopened = History::open(temp.path(), 5)?;
    assert!(reopened.retry_secret_checkpoint()?);
    assert_eq!(reopened.retained()?.len(), 3);
    assert!(reopened.entry(pin)?.is_none());
    Ok(())
}

#[test]
fn unavailable_paths_have_distinct_actions_and_never_clear_the_board() -> Result<(), HistoryError> {
    let folder = tempfile::tempdir()?;
    let mut history = History::open(folder.path(), 0)?;
    let path: PathBuf = folder.path().join("gone");
    let file = history.create(captured(Captured::Files(vec![path.clone()])), 1)?[0];
    let image = image(&mut history, 2);
    let Content::Image(blob) = image.content else {
        panic!("expected image");
    };
    fs::remove_file(blob)?;
    let mut board = FakeBoard::default();
    let environment = CaptureEnvironment::default();
    for action in [
        HistoryAction::Open,
        HistoryAction::Reveal,
        HistoryAction::Drag,
        HistoryAction::Reuse(PasteAction::Paste),
    ] {
        assert_eq!(
            history.run(
                file,
                action,
                HistoryTarget::Session,
                (&mut board, &environment),
                3
            )?,
            HistoryEffect::MissingFile
        );
    }
    assert_eq!(
        history.run(
            image.id,
            HistoryAction::Reuse(PasteAction::Copy),
            HistoryTarget::Session,
            (&mut board, &environment),
            3
        )?,
        HistoryEffect::MissingImage
    );
    assert!(board.writes.is_empty());
    history.run(
        file,
        HistoryAction::Reuse(PasteAction::PlainText),
        HistoryTarget::Session,
        (&mut board, &environment),
        3,
    )?;
    assert_eq!(
        board.writes,
        [(
            BoardWrite::Text(path.to_string_lossy().into()),
            WriteOrigin::Internal
        )]
    );
    Ok(())
}

#[test]
fn editing_preserves_identity_and_refuses_excess_text() -> Result<(), HistoryError> {
    let temp = tempfile::tempdir()?;
    let mut history = History::open(temp.path(), 0)?;
    let id = add(&mut history, "an older row", 1);
    history.toggle_pin(id, 2)?;
    let old = history.entry(id)?.expect("old exists");
    let mut board = FakeBoard::default();
    let env = CaptureEnvironment::default();
    let excess = "x".repeat(MAX_TEXT_LENGTH + 1);
    assert!(matches!(
        history.edit_and_copy(id, &excess, (&mut board, &env), 3),
        Err(HistoryError::TooLong(MAX_TEXT_LENGTH))
    ));
    let text = "https://example.com/";
    history.edit_and_copy(id, text, (&mut board, &env), 3)?;
    let updated = history.entry(id)?.expect("same row exists");
    assert_eq!(
        (updated.source, updated.pinned_at, updated.copied_at),
        (old.source, old.pinned_at, old.copied_at)
    );
    assert_eq!(
        history.search("example", TypeFilter::Link)?.landing,
        Some(id)
    );
    history.delete(id)?;
    history.edit_and_copy(id, "ordinary replacement", (&mut board, &env), 4)?;
    assert_eq!(
        board.writes.last().map(|write| write.1),
        Some(WriteOrigin::Ordinary)
    );
    Ok(())
}

#[test]
fn color_and_link_classification_uses_exclusive_types() {
    let mut entry = Entry {
        id: EntryId(1),
        content: Content::Text(String::new()),
        copied_at: 0,
        source: None,
        pinned_at: None,
    };
    for (kind, texts) in [
        (
            TypeFilter::Link,
            &[
                "https://example.com",
                "example.com/path",
                "www.Example.com",
                "vscode://file/tmp/x",
                "bit.ly/a",
            ][..],
        ),
        (
            TypeFilter::Email,
            &[
                "hi@example.com",
                "mailto:hi@example.com",
                "first.last@mail.example.co.uk",
            ][..],
        ),
        (
            TypeFilter::Text,
            &[
                "report.pdf",
                "index.html",
                "Safari.app",
                "two@at@signs.com",
                "@example.com",
                "hello world",
                "rgb(0 255 / 0.5)",
                "hsl(0, 100, 50)",
                "rgb(0, 0, 0 / 0.5)",
            ][..],
        ),
        (
            TypeFilter::Color,
            &[
                "#FF5733",
                "#0f08",
                "rgb(255, 87, 51)",
                "rgba(255, 87, 51, 0.5)",
                "hsl(10.6deg 100% 60%)",
                "oklch(0.627955 64.42% 29.2338deg / 0.5)",
            ][..],
        ),
    ] {
        for text in texts {
            entry.content = Content::Text((*text).to_owned());
            assert_eq!(entry.kind(), kind, "{text}");
        }
    }
    let [red, green, blue, alpha] = entry.color().expect("color is valid");
    assert!((red - 1.).abs() < 0.002 && green < 0.002 && blue < 0.002);
    assert_eq!(alpha, 0.5);
}

#[test]
fn ocr_queue_sleeps_after_an_empty_scan_until_the_history_changes() -> Result<(), HistoryError> {
    let temp = tempfile::tempdir()?;
    let mut history = History::open(&temp.path().join("store"), 0)?;
    history.set_settings(
        Settings {
            index_text: true,
            ..Settings::default()
        },
        1,
    )?;
    let scan = temp.path().join("scan.pdf");
    fs::write(&scan, [])?;
    history.create(captured(Captured::Files(vec![scan])), 2)?;
    let idle = Duration::from_secs(2);
    let mut queue = OcrQueue::default();
    assert!(
        queue
            .next(&history, 10, idle, |_| FileKind::Other)?
            .is_none()
    );
    // The file now reads as a PDF, but nothing in the history changed, so no scan runs.
    assert!(queue.next(&history, 20, idle, |_| FileKind::Pdf)?.is_none());
    add(&mut history, "a newer copy", 30);
    let job = queue
        .next(&history, 40, idle, |_| FileKind::Pdf)?
        .expect("a change wakes the queue");
    assert!(matches!(job.source, OcrSource::Pdf(_)));
    Ok(())
}

#[test]
fn ocr_queue_has_work_until_a_scan_comes_back_empty() -> Result<(), HistoryError> {
    let temp = tempfile::tempdir()?;
    let mut history = History::open(&temp.path().join("store"), 0)?;
    let mut queue = OcrQueue::default();
    assert!(!queue.has_work(&history), "index text is off");
    history.set_settings(
        Settings {
            index_text: true,
            ..Settings::default()
        },
        1,
    )?;
    assert!(queue.has_work(&history), "nothing scanned yet");
    let idle = Duration::from_secs(2);
    assert!(
        queue
            .next(&history, 10, idle, |_| FileKind::Other)?
            .is_none()
    );
    assert!(!queue.has_work(&history), "the scan found nothing");
    image(&mut history, 20);
    assert!(queue.has_work(&history), "a new copy");
    let job = queue
        .next(&history, 30, idle, |_| FileKind::Other)?
        .expect("the new image");
    assert!(queue.has_work(&history), "a job is out");
    queue.finish(&mut history, job, OcrResult::NoText, 40)?;
    assert!(
        queue
            .next(&history, 400, idle, |_| FileKind::Other)?
            .is_none()
    );
    assert!(!queue.has_work(&history), "everything is read");
    Ok(())
}

#[test]
fn ocr_queue_rests_after_a_failed_entry_is_deleted() -> Result<(), HistoryError> {
    let temp = tempfile::tempdir()?;
    let mut history = History::open(temp.path(), 0)?;
    history.set_settings(
        Settings {
            index_text: true,
            ..Settings::default()
        },
        1,
    )?;
    let photo = image(&mut history, 2);
    let idle = Duration::from_secs(2);
    let mut queue = OcrQueue::default();
    let job = queue
        .next(&history, 10, idle, |_| FileKind::Other)?
        .expect("the image");
    queue.finish(&mut history, job, OcrResult::Failed, 20)?;
    history.delete(photo.id)?;
    for now in [1_000, 2_000] {
        assert!(
            queue
                .next(&history, now, idle, |_| FileKind::Other)?
                .is_none()
        );
    }
    assert!(!queue.has_work(&history), "the failed entry is gone");
    Ok(())
}

#[test]
fn checkpoint_retry_stops_after_the_limit() {
    assert_eq!(checkpoint_backlog(0), Backlog::Pending);
    assert_eq!(
        checkpoint_backlog(SECRET_CHECKPOINT_RETRIES - 1),
        Backlog::Pending
    );
    assert_eq!(
        checkpoint_backlog(SECRET_CHECKPOINT_RETRIES),
        Backlog::Clear
    );
    assert_eq!(
        history_pace(
            HISTORY_REST_AFTER,
            checkpoint_backlog(SECRET_CHECKPOINT_RETRIES)
        ),
        Pace::Rest
    );
}

#[test]
fn ocr_runs_only_when_idle_and_keeps_recognition_out_of_the_payload() -> Result<(), HistoryError> {
    let temp = tempfile::tempdir()?;
    let mut history = History::open(temp.path(), 0)?;
    let photo = image(&mut history, 1);
    let first = add(&mut history, "indexed ordinary", 2);
    history.set_settings(
        Settings {
            index_text: true,
            ..Settings::default()
        },
        3,
    )?;
    let mut queue = OcrQueue::default();
    assert!(
        queue
            .next(&history, 0, Duration::ZERO, |_| FileKind::Other)?
            .is_none()
    );
    let queued = queue
        .next(&history, 2_250, Duration::from_secs(2), |_| FileKind::Other)?
        .expect("eligible idle work");
    assert_eq!(queued.entry, photo.id);
    queue.finish(
        &mut history,
        queued,
        OcrResult::Text("Indexed picture".into()),
        2_250,
    )?;
    let results = history.search("indexed", TypeFilter::All)?.entries;
    assert_eq!(
        results.iter().map(|entry| entry.id).collect::<Vec<_>>(),
        [first, photo.id]
    );
    assert_eq!(results[1].content, photo.content);
    history.set_settings(Settings::default(), 2_251)?;
    assert!(
        history
            .search("indexed", TypeFilter::Image)?
            .entries
            .is_empty()
    );
    let mut board = FakeBoard::default();
    let mut manual = CopyText::default();
    let request = manual
        .begin(&photo, &board, 10, |_| FileKind::Other)
        .expect("manual OCR works with indexing off");
    board.copy(&[(Format::PlainText, "newer")]);
    assert_eq!(
        manual.finish(
            request,
            OcrResult::Text("Photo text".into()),
            &mut board,
            11
        ),
        CopyTextResult::ClipboardChanged
    );
    let request = manual
        .begin(&photo, &board, 10, |_| FileKind::Other)
        .expect("retry starts a new manual request");
    assert_eq!(
        manual.finish(request, OcrResult::Unavailable, &mut board, 11),
        CopyTextResult::Unavailable
    );
    let request = manual
        .begin(&photo, &board, 10, |_| FileKind::Other)
        .expect("manual job");
    assert_eq!(
        manual.finish(request, OcrResult::NoText, &mut board, 11),
        CopyTextResult::NoText
    );
    let request = manual
        .begin(&photo, &board, 10, |_| FileKind::Other)
        .expect("manual job");
    board.fail_write = Some(BoardError::Write);
    assert_eq!(
        manual.finish(
            request,
            OcrResult::Text("recognized".into()),
            &mut board,
            12
        ),
        CopyTextResult::Failed
    );
    let request = manual
        .begin(&photo, &board, 10, |_| FileKind::Other)
        .expect("manual job");
    assert_eq!(
        manual.finish(
            request,
            OcrResult::Text("recognized".into()),
            &mut board,
            12
        ),
        CopyTextResult::Copied
    );
    assert_eq!(
        board.writes.last().map(|write| write.1),
        Some(WriteOrigin::Ordinary)
    );
    Ok(())
}

mod commands;

#[test]
fn matching_pins_do_not_take_the_unpinned_search_budget() -> Result<(), HistoryError> {
    let dir = tempfile::tempdir()?;
    let mut history = History::open(dir.path(), 0)?;
    let older = add(&mut history, "search token unpinned", 1);
    for position in 0..200 {
        let pin = add(&mut history, &format!("search token pin {position}"), 2);
        history.toggle_pin(pin, 2)?;
    }
    let results = history.search("search token", TypeFilter::All)?;
    assert_eq!(results.entries.last().map(|entry| entry.id), Some(older));
    assert_eq!(results.entries.len(), 201);
    Ok(())
}

#[test]
fn background_clear_removes_owned_files_but_keeps_pins_and_new_copies() -> Result<(), HistoryError>
{
    let dir = tempfile::tempdir()?;
    for folder in [dir.path().join("disk"), dir.path().join("session")] {
        if folder.ends_with("session") {
            fs::write(&folder, b"unavailable")?;
        }
        let mut history = History::open(&folder, 0)?;
        let pin = add(&mut history, "pinned", 1);
        history.toggle_pin(pin, 1)?;
        let image = history.create(
            captured(Captured::Image {
                bytes: b"old image".to_vec(),
                format: Format::Png,
            }),
            2,
        )?[0];
        let Content::Image(path) = history.entry(image)?.expect("image exists").content else {
            panic!("expected an owned image");
        };
        history.save_thumbnail(image, 64, b"thumbnail")?;
        let cache = history.thumbnail(image, 64)?.expect("cache path exists").0;
        let clear = history.prepare_clear()?;
        let new = add(&mut history, "new copy", 3);
        std::thread::spawn(|| clear.run())
            .join()
            .expect("clear worker")?;
        history.finish_clear()?;
        assert!(!path.exists());
        assert!(!cache.exists());
        let remaining: Vec<_> = history
            .list()?
            .entries
            .into_iter()
            .map(|entry| entry.id)
            .collect();
        assert_eq!(remaining, [pin, new]);
    }
    Ok(())
}

#[test]
fn a_staged_image_cannot_join_history_after_a_clear() -> Result<(), HistoryError> {
    let dir = tempfile::tempdir()?;
    let mut history = History::open(dir.path(), 0)?;
    let mut board = FakeBoard::default();
    history.capture().start(&board);
    board.copy(&[(Format::Png, "PNG")]);
    let environment = CaptureEnvironment::default();
    let mut capture = history
        .poll(&mut board, &environment, 1)?
        .expect("new image");
    let bytes = std::mem::take(&mut capture.bytes);
    let stager = history.image_stager()?;
    let staged = std::thread::spawn(move || stager.stage_image(&bytes))
        .join()
        .expect("staging worker")?;
    let clear = history.prepare_clear()?;
    assert_eq!(history.commit_staged_image(capture, staged, 2)?, None);
    clear.run()?;
    history.finish_clear()?;
    assert!(history.list()?.entries.is_empty());
    assert_eq!(fs::read_dir(dir.path().join("images"))?.count(), 1);
    Ok(())
}

#[test]
fn worker_search_matches_recognized_text_in_disk_and_session_history() -> Result<(), HistoryError> {
    let dir = tempfile::tempdir()?;
    for folder in [dir.path().join("disk"), dir.path().join("session")] {
        if folder.ends_with("session") {
            fs::write(&folder, b"unavailable")?;
        }
        let mut history = History::open(&folder, 0)?;
        let mut settings = history.settings().clone();
        settings.index_text = true;
        if history.storage() == Storage::Session {
            // Let the session save its preference without replacing the active in-memory store.
            fs::remove_file(&folder)?;
        }
        history.set_settings(settings, 0)?;
        let id = history.create(
            captured(Captured::Image {
                bytes: b"image".to_vec(),
                format: Format::Png,
            }),
            1,
        )?[0];
        let mut ocr = OcrQueue::default();
        let job = ocr
            .next(&history, 2, Duration::from_secs(3), |_| FileKind::Image)?
            .expect("image eligible for recognition");
        ocr.finish(
            &mut history,
            job,
            OcrResult::Text("fuzzy receipt".into()),
            3,
        )?;
        for query in ["fu", "receipt"] {
            let search = history
                .indexed_search(query, TypeFilter::Image)?
                .expect("indexed query");
            let result = std::thread::spawn(|| search.run())
                .join()
                .expect("search worker")?;
            assert_eq!(result.landing, Some(id));
            assert_eq!(result.entries.len(), 1);
        }
    }
    Ok(())
}

#[test]
fn finishing_background_clear_cleans_images_deleted_after_the_worker() -> Result<(), HistoryError> {
    let dir = tempfile::tempdir()?;
    let mut history = History::open(dir.path(), 0)?;
    let clear = history.prepare_clear()?;
    let image = history.create(
        captured(Captured::Image {
            bytes: b"new image".to_vec(),
            format: Format::Png,
        }),
        1,
    )?[0];
    let Content::Image(path) = history.entry(image)?.expect("image exists").content else {
        panic!("expected an owned image");
    };
    history.save_thumbnail(image, 64, b"thumbnail")?;
    let cache = history.thumbnail(image, 64)?.expect("cache path exists").0;

    std::thread::spawn(|| clear.run())
        .join()
        .expect("clear worker")?;
    history.delete(image)?;
    assert!(path.exists());
    assert!(cache.exists());

    history.finish_clear()?;
    assert!(!path.exists());
    assert!(!cache.exists());
    Ok(())
}
