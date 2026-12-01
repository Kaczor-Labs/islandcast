//! Confirmation, typed journal and recovery for the iPhone backup preference.

use serde::{Deserialize, Serialize};
use thiserror::Error;

#[cfg(feature = "storage")]
use super::{Store, StoreError};

#[cfg(feature = "storage")]
const STATE: &str = "backup-settings";
#[cfg(feature = "storage")]
const JOURNAL: &str = "backup-journal";
#[cfg(feature = "storage")]
const LEGACY: &str = "backup-journal-v1";
#[cfg(feature = "storage")]
const DISABLED: Preference = Preference::Boolean(true);

/// A supported current-user, any-host preference value.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub enum Preference {
    Absent,
    Boolean(bool),
    Integer(i64),
    Real(u64),
    Text(String),
}

impl Preference {
    /// Preserves the exact bits of a preference real.
    pub fn real(value: f64) -> Self {
        Self::Real(value.to_bits())
    }
}

/// The current user's automatic backup preference.
pub trait System {
    /// Reads the exact type and value of the preference.
    fn read(&mut self) -> Result<Preference, PreferenceError>;
    /// Writes and synchronizes the exact type, or removes the preference.
    fn write(&mut self, value: &Preference) -> Result<(), PreferenceError>;
}

/// A platform preference access failure.
#[derive(Clone, Copy, Debug, Error, PartialEq, Eq)]
pub enum PreferenceError {
    #[error("the preference has an unsupported type")]
    Unsupported,
    #[error("the preference could not be synchronized")]
    Synchronize,
}

/// The intended state of the setting.
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
pub enum Toggle {
    #[default]
    Off,
    On,
}

#[cfg(feature = "storage")]
#[derive(Default, Deserialize, Serialize)]
struct State {
    toggle: Toggle,
    #[serde(default)]
    skip_corrupt_restore: bool,
}

#[cfg(feature = "storage")]
#[derive(Debug, Deserialize, PartialEq, Serialize)]
struct Journal {
    previous: Preference,
    applied: Preference,
}

/// The Settings state to display after reading the preference.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Status {
    pub toggle: Toggle,
    pub automatic_backups: Toggle,
    pub needs_confirmation: bool,
}

#[cfg(feature = "storage")]
/// A failed apply or restore with a typed cause.
#[derive(Debug, Error)]
pub enum Error {
    #[error("couldn’t turn off iPhone auto backups: {0}")]
    Apply(#[source] PreferenceError),
    #[error("couldn’t restore iPhone auto backups: {0}")]
    Restore(#[source] PreferenceError),
    #[error("couldn’t access the iPhone backup journal: {0}")]
    Storage(#[from] StoreError),
    #[error("couldn’t verify the iPhone backup journal")]
    UnverifiedJournal,
    #[error("the backup change needs confirmation from Settings")]
    Confirmation,
}

#[cfg(feature = "storage")]
fn state(store: &Store) -> Result<State, StoreError> {
    Ok(store.read(STATE)?.unwrap_or_default())
}

#[cfg(feature = "storage")]
fn journal(store: &Store) -> Result<Option<Journal>, StoreError> {
    match store.read(JOURNAL)? {
        Some(journal) => Ok(Some(journal)),
        None => store.read(LEGACY),
    }
}

#[cfg(feature = "storage")]
fn save_journal(store: &Store, entry: &Journal) -> Result<(), Error> {
    store.write(JOURNAL, entry)?;
    if store.read(JOURNAL)?.as_ref() != Some(entry) {
        return Err(Error::UnverifiedJournal);
    }
    Ok(clear_skip(store)?)
}

#[cfg(feature = "storage")]
/// A journal that loads again ends the quiet skip
/// (Tinycast/Features/Notchcast/IPhoneBackup/Service/IPhoneBackupStore.swift:82 and :150).
fn clear_skip(store: &Store) -> Result<(), StoreError> {
    let mut state = state(store)?;
    if state.skip_corrupt_restore {
        state.skip_corrupt_restore = false;
        store.write(STATE, &state)?;
    }
    Ok(())
}

#[cfg(feature = "storage")]
fn clear_journal(store: &Store) -> Result<(), StoreError> {
    store.remove(LEGACY)?;
    store.remove(JOURNAL)
}

#[cfg(feature = "storage")]
/// Imports an earlier local journal if no current journal exists.
pub fn import_legacy(store: &Store, previous: Preference) -> Result<(), Error> {
    if journal(store)?.is_none() {
        store.write(
            LEGACY,
            &Journal {
                previous,
                applied: DISABLED,
            },
        )?;
    }
    Ok(())
}

#[cfg(feature = "storage")]
/// Enables the setting and stages confirmation without changing the system preference.
pub fn request(store: &Store) -> Result<(), Error> {
    let mut state = state(store)?;
    state.toggle = Toggle::On;
    store.write(STATE, &state)?;
    Ok(())
}

#[cfg(feature = "storage")]
/// Reads the preference and reports whether Settings should ask for confirmation.
pub fn status(store: &Store, system: &mut impl System) -> Result<Status, Error> {
    let state = state(store)?;
    let value = system.read().map_err(Error::Apply)?;
    Ok(Status {
        toggle: state.toggle,
        automatic_backups: if value == DISABLED {
            Toggle::Off
        } else {
            Toggle::On
        },
        needs_confirmation: state.toggle == Toggle::On
            && !(value == DISABLED && journal(store)?.is_some()),
    })
}

#[cfg(feature = "storage")]
/// Cancels the unconfirmed request without writing to the preference.
pub fn dismiss_confirmation(store: &Store) -> Result<(), Error> {
    let mut state = state(store)?;
    state.toggle = Toggle::Off;
    store.write(STATE, &state)?;
    Ok(())
}

#[cfg(feature = "storage")]
/// Journals and verifies the previous preference before applying a confirmed change.
pub fn confirm(store: &Store, system: &mut impl System) -> Result<Status, Error> {
    if state(store)?.toggle != Toggle::On {
        return Err(Error::Confirmation);
    }
    let preparation = (|| {
        let previous = system.read().map_err(Error::Apply)?;
        let existing = journal(store)?;
        if previous == DISABLED && existing.is_some() {
            return Ok(false);
        }
        save_journal(
            store,
            &Journal {
                previous,
                applied: DISABLED,
            },
        )?;
        Ok(true)
    })();

    match preparation {
        Ok(true) => {
            if let Err(error) = system.write(&DISABLED) {
                dismiss_confirmation(store)?;
                restore(store, system)?;
                return Err(Error::Apply(error));
            }
        }
        Ok(false) => {}
        Err(error) => {
            dismiss_confirmation(store)?;
            return Err(error);
        }
    }
    status(store, system)
}

#[cfg(feature = "storage")]
/// Disables the setting and undoes the change when the exact written value is still present.
pub fn disable(store: &Store, system: &mut impl System) -> Result<Status, Error> {
    dismiss_confirmation(store)?;
    if let Err(error) = restore(store, system) {
        let mut state = state(store)?;
        if !state.skip_corrupt_restore {
            state.toggle = Toggle::On;
            store.write(STATE, &state)?;
        }
        return Err(error);
    }
    status(store, system)
}

#[cfg(feature = "storage")]
/// Recovers a pending restore or clears a stale enabled flag after launch.
pub fn reconcile(store: &Store, system: &mut impl System) -> Result<(), Error> {
    let state = state(store)?;
    if state.toggle == Toggle::Off {
        return restore(store, system);
    }
    if state.skip_corrupt_restore {
        return Ok(());
    }
    match journal(store) {
        Ok(Some(entry)) if system.read().map_err(Error::Restore)? == entry.applied => Ok(()),
        Ok(_) => {
            clear_journal(store)?;
            dismiss_confirmation(store)
        }
        Err(error) => {
            dismiss_confirmation(store)?;
            mark_corrupt(store, error)
        }
    }
}

#[cfg(feature = "storage")]
fn restore(store: &Store, system: &mut impl System) -> Result<(), Error> {
    let skipping = state(store)?.skip_corrupt_restore;
    let entry = match journal(store) {
        Ok(Some(entry)) => entry,
        Ok(None) => return Ok(clear_skip(store)?),
        Err(_) if skipping => return Ok(()),
        Err(error) => return mark_corrupt(store, error),
    };
    if entry.applied != DISABLED {
        let mut state = state(store)?;
        state.skip_corrupt_restore = true;
        store.write(STATE, &state)?;
        return Err(Error::UnverifiedJournal);
    }
    if system.read().map_err(Error::Restore)? == entry.applied {
        system.write(&entry.previous).map_err(Error::Restore)?;
    }
    clear_journal(store)?;
    Ok(clear_skip(store)?)
}

#[cfg(feature = "storage")]
fn mark_corrupt(store: &Store, error: StoreError) -> Result<(), Error> {
    if matches!(error, StoreError::Encoding(_)) {
        let mut state = state(store)?;
        state.skip_corrupt_restore = true;
        store.write(STATE, &state)?;
    }
    Err(error.into())
}

#[cfg(all(test, feature = "storage"))]
mod tests {
    use super::*;

    struct Fake {
        value: Preference,
        fail: usize,
        writes: Vec<Preference>,
    }

    impl Fake {
        fn new(value: Preference) -> Self {
            Self {
                value,
                fail: 0,
                writes: Vec::new(),
            }
        }
    }

    impl System for Fake {
        fn read(&mut self) -> Result<Preference, PreferenceError> {
            Ok(self.value.clone())
        }

        fn write(&mut self, value: &Preference) -> Result<(), PreferenceError> {
            self.writes.push(value.clone());
            if self.fail > 0 {
                if self.fail == 2 || value == &DISABLED {
                    self.value = DISABLED;
                }
                self.fail -= 1;
                return Err(PreferenceError::Synchronize);
            }
            self.value = value.clone();
            Ok(())
        }
    }

    #[test]
    fn confirmation_and_undo_preserve_exact_values() {
        for value in [
            Preference::Absent,
            Preference::Boolean(false),
            Preference::Integer(1),
            Preference::real(-0.0),
            Preference::Text("true".into()),
            DISABLED,
        ] {
            let store = Store::memory();
            let mut system = Fake::new(value.clone());
            request(&store).unwrap();
            assert!(status(&store, &mut system).unwrap().needs_confirmation);
            dismiss_confirmation(&store).unwrap();
            assert!(system.writes.is_empty());
            request(&store).unwrap();
            confirm(&store, &mut system).unwrap();
            confirm(&store, &mut system).unwrap();
            disable(&store, &mut system).unwrap();
            assert_eq!(system.value, value);
            assert!(journal(&store).unwrap().is_none());
        }
    }

    #[test]
    fn failed_sync_can_have_written_and_launch_retries_pending_restore() {
        let store = Store::memory();
        let mut system = Fake::new(Preference::Absent);
        system.fail = 2;
        request(&store).unwrap();
        assert!(matches!(
            confirm(&store, &mut system),
            Err(Error::Restore(_))
        ));
        assert_eq!(system.value, DISABLED);
        assert!(journal(&store).unwrap().is_some());
        assert_eq!(state(&store).unwrap().toggle, Toggle::Off);
        reconcile(&store, &mut system).unwrap();
        assert_eq!(system.value, Preference::Absent);
        assert!(journal(&store).unwrap().is_none());
    }

    #[test]
    fn a_repaired_journal_restores_again() {
        let store = Store::memory();
        let mut system = Fake::new(Preference::Boolean(false));
        request(&store).unwrap();
        confirm(&store, &mut system).unwrap();
        store.write(JOURNAL, &"bad").unwrap();
        assert!(disable(&store, &mut system).is_err());
        assert!(disable(&store, &mut system).is_ok());
        let repaired = Journal {
            previous: Preference::Boolean(false),
            applied: DISABLED,
        };
        store.write(JOURNAL, &repaired).unwrap();
        disable(&store, &mut system).unwrap();
        assert_eq!(system.value, Preference::Boolean(false));
    }

    #[test]
    fn undo_preserves_an_external_edit_and_corrupt_journal_is_reported_once() {
        let store = Store::memory();
        let mut system = Fake::new(Preference::Boolean(false));
        request(&store).unwrap();
        confirm(&store, &mut system).unwrap();
        system.value = Preference::Integer(1);
        disable(&store, &mut system).unwrap();
        assert_eq!(system.value, Preference::Integer(1));
        store.write(JOURNAL, &"bad").unwrap();
        assert!(reconcile(&store, &mut system).is_err());
        assert!(reconcile(&store, &mut system).is_ok());
        assert_eq!(
            store.read::<String>(JOURNAL).unwrap().as_deref(),
            Some("bad")
        );
    }
}
