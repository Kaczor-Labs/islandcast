// Ported from Tinycast ea30b309809b1337a7716c4239a28a119d831fc5 (AGPL-3.0-or-later):
// Tests/{HyperKeyTests,HyperKeyFixtures}.swift (remapping and ownership).

use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;

use super::*;

const F18: Mapping = Mapping::CAPS_TO_F18;
const CONTROL: Mapping = Mapping::CAPS_TO_RIGHT_CONTROL;
const ORIGINAL: Mapping = Mapping {
    source: Mapping::CAPS_LOCK,
    destination: 0x7_0000_0029,
};
const OTHER: Mapping = Mapping {
    source: 0x7_0000_00e7,
    destination: 0x7_0000_00e6,
};

struct Fake {
    connected: RefCell<BTreeSet<u64>>,
    entries: RefCell<BTreeMap<u64, Vec<Mapping>>>,
    rejected: RefCell<BTreeSet<u64>>,
    writes: Cell<usize>,
    journal: PathBuf,
    before_write: RefCell<Option<String>>,
}

impl Fake {
    fn new(journal: &Path) -> Self {
        Self {
            connected: RefCell::new([1].into()),
            entries: RefCell::default(),
            rejected: RefCell::default(),
            writes: Cell::default(),
            journal: journal.into(),
            before_write: RefCell::default(),
        }
    }

    fn set(&self, id: u64, mappings: &[Mapping]) {
        self.entries.borrow_mut().insert(id, mappings.to_vec());
    }

    fn get(&self, id: u64) -> Vec<Mapping> {
        self.entries.borrow().get(&id).cloned().unwrap_or_default()
    }

    fn apply(&self, mapping: Option<Mapping>, connected: Option<u64>) -> (bool, bool, bool) {
        let journal = Journal {
            path: self.journal.clone(),
            boot: Some("boot".into()),
        };
        let Ok(records) = journal.read("boot") else {
            return (false, false, false);
        };
        reconcile(self, &self.journal, records, mapping, connected)
    }
}

impl Keyboards for Fake {
    fn keyboards(&self) -> Vec<Keyboard> {
        self.connected
            .borrow()
            .iter()
            .map(|&id| Keyboard {
                id,
                name: if id == 3 {
                    "Karabiner DriverKit VirtualHIDKeyboard".into()
                } else {
                    format!("Keyboard {id}")
                },
                vendor: 0,
                product: 0,
            })
            .collect()
    }

    fn mappings(&self, keyboard: &Keyboard) -> Vec<Mapping> {
        self.get(keyboard.id)
    }

    fn set_mappings(&self, keyboard: &Keyboard, mappings: &[Mapping]) -> bool {
        self.writes.set(self.writes.get() + 1);
        *self.before_write.borrow_mut() = std::fs::read_to_string(&self.journal).ok();
        if self.rejected.borrow().contains(&keyboard.id) {
            return false;
        }
        self.set(keyboard.id, mappings);
        true
    }
}

#[test]
fn switching_routes_and_hot_plug_preserve_other_mappings() {
    let folder = tempfile::tempdir().unwrap();
    let fake = Fake::new(&folder.path().join("journal"));
    fake.set(1, &[ORIGINAL, OTHER]);
    assert_eq!(fake.apply(Some(F18), None), (true, true, false));
    assert_eq!(fake.get(1), [OTHER, F18]);
    assert!(fake.journal.exists());
    assert_eq!(fake.apply(Some(F18), None), (true, false, false));
    assert_eq!(fake.writes.get(), 1);
    fake.connected.borrow_mut().insert(2);
    fake.set(1, &[ORIGINAL, OTHER]);
    assert!(fake.apply(Some(F18), Some(2)).0);
    assert_eq!(fake.get(1), [ORIGINAL, OTHER]);
    assert_eq!(fake.get(2), [F18]);
    fake.set(2, &[]);
    assert_eq!(fake.apply(Some(F18), None), (true, true, false));
    assert_eq!(fake.get(2), [F18]);
    assert_eq!(fake.apply(Some(F18), None), (true, false, false));
    assert!(fake.apply(Some(CONTROL), None).0);
    assert_eq!(fake.get(1), [OTHER, CONTROL]);
    assert_eq!(fake.get(2), [CONTROL]);
    assert!(fake.apply(None, None).0);
    assert_eq!(fake.get(1), [OTHER, ORIGINAL]);
    assert!(fake.get(2).is_empty());
    assert!(!fake.journal.exists());
}

#[test]
fn rejected_mappings_retry_and_partial_success_is_cleaned_up() {
    let folder = tempfile::tempdir().unwrap();
    let fake = Fake::new(&folder.path().join("journal"));
    fake.rejected.borrow_mut().insert(1);
    assert!(!fake.apply(Some(F18), None).0);
    assert!(fake.get(1).is_empty());
    fake.connected.borrow_mut().insert(2);
    assert!(fake.apply(Some(F18), None).0);
    assert_eq!(fake.get(2), [F18]);
    fake.rejected.borrow_mut().clear();
    assert!(fake.apply(Some(F18), None).0);
    assert_eq!(fake.get(1), [F18]);
    fake.set(1, &[]);
    fake.rejected.borrow_mut().extend([1, 2]);
    assert!(!fake.apply(Some(CONTROL), None).0);
    assert_eq!(fake.get(2), [F18]);
    assert!(!fake.apply(None, None).0);
    assert!(fake.journal.exists());
    fake.rejected.borrow_mut().clear();
    assert!(fake.apply(None, None).0);
    assert!(fake.get(1).is_empty());
    assert!(fake.get(2).is_empty());
    assert!(!fake.journal.exists());
}

#[test]
fn cleanup_ignores_preexisting_or_replaced_routes() {
    let folder = tempfile::tempdir().unwrap();
    let fake = Fake::new(&folder.path().join("journal"));
    fake.set(1, &[F18, OTHER]);
    assert!(fake.apply(Some(F18), None).0);
    assert!(fake.apply(None, None).0);
    assert_eq!(fake.get(1), [F18, OTHER]);
    assert!(fake.apply(Some(CONTROL), None).0);
    assert!(fake.apply(None, None).0);
    assert_eq!(fake.get(1), [OTHER, F18]);
    assert!(fake.apply(Some(CONTROL), None).0);
    fake.set(1, &[ORIGINAL, OTHER]);
    assert!(fake.apply(None, None).0);
    assert_eq!(fake.get(1), [ORIGINAL, OTHER]);
}

#[test]
fn crash_recovery_restores_either_side_of_a_route_change() {
    let folder = tempfile::tempdir().unwrap();
    let fake = Fake::new(&folder.path().join("journal"));
    fake.set(1, &[ORIGINAL, OTHER]);
    assert!(fake.apply(Some(F18), None).0);
    assert!(fake.apply(Some(CONTROL), None).0);
    let before_write = fake.before_write.borrow().clone().unwrap();
    for installed in [F18, CONTROL] {
        std::fs::write(&fake.journal, &before_write).unwrap();
        fake.set(1, &[installed, OTHER]);
        assert!(fake.apply(None, None).0);
        assert_eq!(fake.get(1), [OTHER, ORIGINAL]);
        assert!(!fake.journal.exists());
    }
}

#[test]
fn reconnect_retries_pending_cleanup_only_with_ownership() {
    let folder = tempfile::tempdir().unwrap();
    let fake = Fake::new(&folder.path().join("journal"));
    let path = folder.path().join("lock");
    let mut first = InstanceLock::new(path.clone());
    let mut second = InstanceLock::new(path);
    assert!(first.acquire());
    assert!(first.acquire());
    assert!(!second.acquire());
    assert_eq!(second.holder(), i32::try_from(std::process::id()).ok());
    assert!(fake.apply(Some(F18), None).0);
    let current = std::fs::read_to_string(&fake.journal).unwrap();
    fake.connected.borrow_mut().clear();
    assert!(!fake.apply(None, None).0);
    // A concurrent spawn can inherit the descriptor before close-on-exec takes effect.
    let inherited = first.file.as_ref().unwrap().try_clone().unwrap();
    first.release();
    assert!(second.acquire());
    drop(inherited);
    fake.connected.borrow_mut().insert(1);
    assert!(!first.acquire());
    assert_eq!(std::fs::read_to_string(&fake.journal).unwrap(), current);
    assert_eq!(fake.get(1), [F18]);
    second.release();
    assert!(first.acquire());
    assert!(fake.apply(None, Some(1)).0);
    first.release();
    assert!(fake.get(1).is_empty());
    assert!(second.acquire());
    assert!(!fake.journal.exists());
    assert!(!InstanceLock::new(folder.path().join("missing/lock")).acquire());
}

#[test]
fn waiting_owner_reads_the_current_journal_and_skips_another_owners_cleanup() {
    let folder = tempfile::tempdir().unwrap();
    let fake = Fake::new(&folder.path().join("journal"));
    let path = folder.path().join("lock");
    let mut owner = InstanceLock::new(path.clone());
    let mut waiting = InstanceLock::new(path);
    assert!(owner.acquire());
    fake.set(1, &[ORIGINAL, OTHER]);
    assert!(fake.apply(Some(F18), None).0);
    let journal = std::fs::read_to_string(&fake.journal).unwrap();
    let writes = fake.writes.get();
    assert!(!waiting.acquire());
    assert_eq!(fake.get(1), [OTHER, F18]);
    assert_eq!(std::fs::read_to_string(&fake.journal).unwrap(), journal);
    assert_eq!(fake.writes.get(), writes);
    assert!(fake.apply(Some(CONTROL), None).0);
    owner.release();
    assert!(waiting.acquire());
    assert!(fake.apply(None, None).0);
    assert_eq!(fake.get(1), [OTHER, ORIGINAL]);
    waiting.release();
    assert!(owner.acquire());
    assert!(fake.apply(Some(CONTROL), None).0);
    assert!(!waiting.acquire());
    assert_eq!(fake.get(1), [OTHER, CONTROL]);
}

#[test]
fn the_virtual_keyboard_is_mapped_and_reports_a_displaced_caps_lock() {
    let folder = tempfile::tempdir().unwrap();
    let fake = Fake::new(&folder.path().join("journal"));
    fake.connected.borrow_mut().clear();
    assert_eq!(fake.apply(Some(F18), None), (true, false, false));
    fake.connected.borrow_mut().insert(3);
    fake.set(3, &[ORIGINAL, OTHER]);
    assert_eq!(fake.apply(Some(F18), Some(3)), (true, true, true));
    assert_eq!(fake.apply(Some(F18), None), (true, false, true));
    assert!(fake.apply(None, None).0);
    assert_eq!(fake.get(3), [OTHER, ORIGINAL]);
}

#[test]
fn clearing_a_mapping_without_a_journal_unschedules_the_hid_observer() {
    let folder = tempfile::tempdir().unwrap();
    let mut remapper = Remapper::new(folder.path().join("journal"));
    remapper.system().expect("HID client is available");
    remapper.mapping = Some(F18);
    remapper.sync_observer();
    assert!(!remapper.has_journal());
    assert!(remapper.system().unwrap().is_observing());

    remapper.clear_mapping();

    assert_eq!(remapper.mapping, None);
    assert!(!remapper.system().unwrap().is_observing());
}

#[test]
fn unreadable_recovery_data_blocks_writes_and_preserves_ownership() {
    let folder = tempfile::tempdir().unwrap();
    let fake = Fake::new(&folder.path().join("journal"));
    fake.set(1, &[ORIGINAL]);
    assert!(fake.apply(Some(F18), None).0);
    let journal = std::fs::read(&fake.journal).unwrap();
    let writes = fake.writes.get();
    for damaged in [b"\xff".as_slice(), b"{"] {
        std::fs::write(&fake.journal, damaged).unwrap();
        assert!(!fake.apply(Some(CONTROL), None).0);
        assert_eq!(std::fs::read(&fake.journal).unwrap(), damaged);
        assert_eq!(fake.get(1), [F18]);
        assert_eq!(fake.writes.get(), writes);
    }
    std::fs::write(&fake.journal, journal).unwrap();
    assert!(fake.apply(None, None).0);
    assert_eq!(fake.get(1), [ORIGINAL]);
}

#[test]
fn prior_boot_journal_does_not_restore_a_current_keyboard() {
    let folder = tempfile::tempdir().unwrap();
    let fake = Fake::new(&folder.path().join("journal"));
    fake.set(1, &[ORIGINAL]);
    assert!(fake.apply(Some(F18), None).0);

    let mut recovery: Recovery =
        serde_json::from_slice(&std::fs::read(&fake.journal).unwrap()).unwrap();
    assert!(!recovery.keyboards.is_empty());
    recovery.boot_session_id = "previous-boot".into();
    std::fs::write(&fake.journal, recovery.encode()).unwrap();
    let writes = fake.writes.get();

    assert!(fake.apply(None, None).0);
    assert_eq!(fake.writes.get(), writes);
    assert_eq!(fake.get(1), [F18]);
}
