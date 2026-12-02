//! The Finder switches and the journal that lets every change be undone.

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, TryLockError};

use serde::{Deserialize, Serialize};

use super::{BackendError, Error, Location, Tweak, Value};

pub const JOURNAL_FILE: &str = "mac-tools-journal.json";
const JOURNAL_VERSION: u32 = 1;

/// The preference and file-flag calls the switches need.
pub trait PreferenceBackend {
    /// # Errors
    /// The value can't be read or has an unsupported type.
    fn read(&self, domain: &str, key: &str) -> Result<Option<Value>, BackendError>;
    /// # Errors
    /// The write failed.
    fn write(&self, domain: &str, key: &str, value: &Value) -> Result<(), BackendError>;
    /// # Errors
    /// The delete failed.
    fn delete(&self, domain: &str, key: &str) -> Result<(), BackendError>;
    /// Reads the value back the way the system stored it, after a write.
    ///
    /// # Errors
    /// The domain can't be exported.
    fn export_verify(&self, domain: &str, key: &str) -> Result<Option<Value>, BackendError>;
    /// Whether a configuration profile forces the value.
    fn is_forced(&self, domain: &str, key: &str) -> bool;
    /// # Errors
    /// Finder could not be relaunched.
    fn killall_finder(&self) -> Result<(), BackendError>;
    /// # Errors
    /// The folder's flags can't be read.
    fn library_hidden(&self) -> Result<bool, BackendError>;
    /// # Errors
    /// The flag could not be changed.
    fn chflags_library(&self, hidden: bool) -> Result<(), BackendError>;
}

/// One value Islandcast changed and what it was before the first change.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct JournalEntry {
    pub location: Location,
    /// `None`: the key was absent.
    pub original: Option<Value>,
    pub written: Value,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Journal {
    pub version: u32,
    pub entries: Vec<JournalEntry>,
}

/// What the page shows for one switch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TweakState {
    pub tweak: Tweak,
    /// `None` when the value can't be read.
    pub on: Option<bool>,
    pub managed: bool,
    /// Islandcast changed it and can undo it.
    pub changed: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Snapshot {
    pub tweaks: Vec<TweakState>,
    pub corrupt_journal: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct UndoReport {
    pub restored: usize,
    /// Changed again outside Islandcast after its write, so left as they are and forgotten.
    pub skipped: usize,
    pub failed: usize,
}

/// The switches over a backend, with their journal in `folder`.
pub struct FinderTweaks<B> {
    backend: B,
    journal: PathBuf,
    busy: Mutex<()>,
}

impl<B: PreferenceBackend> FinderTweaks<B> {
    pub fn new(backend: B, folder: &Path) -> Self {
        Self {
            backend,
            journal: folder.join(JOURNAL_FILE),
            busy: Mutex::new(()),
        }
    }

    pub(crate) fn lock(&self) -> Result<MutexGuard<'_, ()>, Error> {
        match self.busy.try_lock() {
            Ok(guard) => Ok(guard),
            Err(TryLockError::WouldBlock) => Err(Error::Busy),
            Err(TryLockError::Poisoned(_)) => panic!("mac tools lock poisoned"),
        }
    }

    /// The journal, under canonical domain names, first entry per place kept.
    ///
    /// # Errors
    /// The journal file exists and is not a journal.
    pub fn journal(&self) -> Result<Journal, Error> {
        let text = match fs::read_to_string(&self.journal) {
            Ok(text) => text,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return Ok(Journal {
                    version: JOURNAL_VERSION,
                    entries: Vec::new(),
                });
            }
            Err(_) => return Err(Error::CorruptJournal),
        };
        let journal: Journal = serde_json::from_str(&text).map_err(|_| Error::CorruptJournal)?;
        if journal.version != JOURNAL_VERSION {
            return Err(Error::CorruptJournal);
        }
        let mut entries: Vec<JournalEntry> = Vec::with_capacity(journal.entries.len());
        for mut entry in journal.entries {
            entry.location = entry.location.canonical();
            if !entries.iter().any(|kept| kept.location == entry.location) {
                entries.push(entry);
            }
        }
        Ok(Journal {
            version: JOURNAL_VERSION,
            entries,
        })
    }

    fn save(&self, journal: &Journal) -> Result<(), Error> {
        let failed = |error: &dyn std::fmt::Display| Error::Journal(error.to_string());
        let folder = self.journal.parent().unwrap_or(Path::new("."));
        fs::create_dir_all(folder).map_err(|error| failed(&error))?;
        let text = serde_json::to_vec_pretty(journal).map_err(|error| failed(&error))?;
        let mut staged = tempfile::NamedTempFile::new_in(folder).map_err(|error| failed(&error))?;
        staged
            .write_all(&text)
            .and_then(|()| staged.as_file().sync_all())
            .map_err(|error| failed(&error))?;
        staged
            .persist(&self.journal)
            .map_err(|error| failed(&error.error))?;
        Ok(())
    }

    /// Reads the switches. Runs no write and takes no lock.
    pub fn snapshot(&self) -> Snapshot {
        let journal = self.journal();
        let corrupt_journal = journal.is_err();
        let entries = journal.map(|journal| journal.entries).unwrap_or_default();
        let tweaks = Tweak::ALL
            .into_iter()
            .map(|tweak| {
                let location = tweak.location();
                TweakState {
                    tweak,
                    on: self
                        .read(&location)
                        .ok()
                        .map(|value| tweak.is_on(value.as_ref())),
                    managed: self.forced(&location),
                    changed: entries.iter().any(|entry| entry.location == location),
                }
            })
            .collect();
        Snapshot {
            tweaks,
            corrupt_journal,
        }
    }

    /// Turns one switch on or off. The first change records the value it replaces; putting
    /// that value back settles the entry. The journal is saved before the system changes, so
    /// a crash in between still knows the original.
    ///
    /// # Errors
    /// See [`Error`]; on failure the system value and the journal are as they were.
    pub fn set(&self, tweak: Tweak, on: bool) -> Result<(), Error> {
        let _busy = self.lock()?;
        let before = self.journal()?;
        let location = tweak.location();
        if self.forced(&location) {
            return Err(Error::Managed(tweak.title()));
        }
        let current = self.read(&location)?;
        let mut journal = before.clone();
        let target = match journal
            .entries
            .iter()
            .position(|entry| entry.location == location)
        {
            Some(index) if tweak.is_on(journal.entries[index].original.as_ref()) == on => {
                journal.entries.remove(index).original
            }
            Some(index) => {
                let written = tweak.written(on);
                journal.entries[index].written = written.clone();
                Some(written)
            }
            None if tweak.is_on(current.as_ref()) == on => return Ok(()),
            None => {
                let written = tweak.written(on);
                journal.entries.push(JournalEntry {
                    location: location.clone(),
                    original: current.clone(),
                    written: written.clone(),
                });
                Some(written)
            }
        };
        self.save(&journal)?;
        if let Err(error) = self.apply_verified(&location, target.as_ref()) {
            let _ = self.apply(&location, current.as_ref());
            let _ = self.save(&before);
            return Err(error);
        }
        if tweak.restarts_finder() {
            self.backend.killall_finder()?;
        }
        Ok(())
    }

    /// Puts back every value Islandcast changed. A value changed again outside Islandcast is
    /// left as it is, and a value already back at its original is forgotten; both leave the
    /// journal. Finder relaunches once for the batch.
    ///
    /// # Errors
    /// Another change is running or the journal is damaged.
    pub fn undo_all(&self) -> Result<UndoReport, Error> {
        let _busy = self.lock()?;
        let mut journal = self.journal()?;
        let mut report = UndoReport::default();
        let mut restart = false;
        let mut kept = Vec::new();
        for entry in std::mem::take(&mut journal.entries) {
            let location = &entry.location;
            let Ok(current) = self.read(location) else {
                report.failed += 1;
                kept.push(entry);
                continue;
            };
            if same(current.as_ref(), entry.original.as_ref()) {
                continue;
            }
            if !same(current.as_ref(), Some(&entry.written)) {
                report.skipped += 1;
                continue;
            }
            if self.forced(location) {
                report.failed += 1;
                kept.push(entry);
                continue;
            }
            match self.apply_verified(location, entry.original.as_ref()) {
                Ok(()) => {
                    report.restored += 1;
                    restart |= Tweak::for_location(location).is_none_or(Tweak::restarts_finder);
                }
                Err(_) => {
                    let _ = self.apply(location, current.as_ref());
                    report.failed += 1;
                    kept.push(entry);
                }
            }
        }
        journal.entries = kept;
        self.save(&journal)?;
        if restart {
            self.backend.killall_finder()?;
        }
        Ok(report)
    }

    fn read(&self, location: &Location) -> Result<Option<Value>, BackendError> {
        match location {
            Location::Default { domain, key } => self.backend.read(domain, key),
            Location::LibraryFolder => self
                .backend
                .library_hidden()
                .map(|hidden| Some(Value::Bool(hidden))),
        }
    }

    fn forced(&self, location: &Location) -> bool {
        match location {
            Location::Default { domain, key } => self.backend.is_forced(domain, key),
            Location::LibraryFolder => false,
        }
    }

    /// Writes `value`, or deletes the key for `None`.
    fn apply(&self, location: &Location, value: Option<&Value>) -> Result<(), BackendError> {
        match (location, value) {
            (Location::Default { domain, key }, Some(value)) => {
                self.backend.write(domain, key, value)
            }
            (Location::Default { domain, key }, None) => self.backend.delete(domain, key),
            (Location::LibraryFolder, value) => self
                .backend
                .chflags_library(value.and_then(Value::as_bool).unwrap_or(true)),
        }
    }

    /// Applies `value` and reads it back, so a write the system dropped is an error.
    fn apply_verified(&self, location: &Location, value: Option<&Value>) -> Result<(), Error> {
        self.apply(location, value)?;
        let stored = match location {
            Location::Default { domain, key } => self.backend.export_verify(domain, key)?,
            Location::LibraryFolder => Some(Value::Bool(self.backend.library_hidden()?)),
        };
        if same(stored.as_ref(), value) {
            Ok(())
        } else {
            Err(Error::Refused)
        }
    }
}

/// Equal values, or two booleans macOS reads the same way.
fn same(left: Option<&Value>, right: Option<&Value>) -> bool {
    match (left, right) {
        (Some(left), Some(right)) => {
            left == right
                || left
                    .as_bool()
                    .is_some_and(|flag| right.as_bool() == Some(flag))
        }
        (None, None) => true,
        _ => false,
    }
}
