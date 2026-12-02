// Ported from Tinycast ea30b309809b1337a7716c4239a28a119d831fc5 (AGPL-3.0-or-later):
// Tinycast/Features/HotKeys/Service/{KeyboardRemapper,RemapInstanceLock}.swift.

use std::collections::BTreeMap;
use std::ffi::CString;
use std::fs::File;
use std::io::{self, Write};
use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use islandcast_core::hyper_key::{Mapping, Recovery, SavedMapping, is_karabiner_keyboard};

use super::hid::{HidSystem, Keyboard};

pub(super) struct InstanceLock {
    path: PathBuf,
    file: Option<File>,
}

impl InstanceLock {
    pub(super) fn new(path: PathBuf) -> Self {
        Self { path, file: None }
    }

    pub(super) fn acquire(&mut self) -> bool {
        if self.file.is_some() {
            return true;
        }
        let Ok(path) = CString::new(self.path.as_os_str().as_bytes()) else {
            return false;
        };
        // SAFETY: the C string is terminated, and the creation mode grants only the owner access.
        let fd = unsafe {
            libc::open(
                path.as_ptr(),
                libc::O_CREAT | libc::O_RDWR | libc::O_CLOEXEC | libc::O_NOFOLLOW,
                0o600,
            )
        };
        if fd < 0 {
            return false;
        }
        // SAFETY: open returned a new descriptor, transferred to this File once.
        let mut file = unsafe { File::from_raw_fd(fd) };
        // SAFETY: fd stays open for this call and flock is nonblocking.
        if unsafe { libc::flock(fd, libc::LOCK_EX | libc::LOCK_NB) } != 0 {
            return false;
        }
        if let Err(error) = file
            .set_len(0)
            .and_then(|()| write!(file, "{}", std::process::id()))
        {
            log::warn!("Could not record Hyper Key lock owner: {error}");
        }
        self.file = Some(file);
        true
    }

    pub(super) fn holder(&self) -> Option<i32> {
        std::fs::read_to_string(&self.path).ok()?.parse().ok()
    }

    pub(super) fn release(&mut self) {
        let Some(file) = self.file.take() else { return };
        // SAFETY: file owns a live descriptor. Unlock before closing it because a
        // concurrent spawn may still hold a copy.
        if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_UN) } != 0 {
            log::warn!(
                "Could not release the Hyper Key lock: {}",
                io::Error::last_os_error()
            );
        }
    }
}

trait Keyboards {
    fn keyboards(&self) -> Vec<Keyboard>;
    fn mappings(&self, keyboard: &Keyboard) -> Vec<Mapping>;
    fn set_mappings(&self, keyboard: &Keyboard, mappings: &[Mapping]) -> bool;
}

impl Keyboards for HidSystem {
    fn keyboards(&self) -> Vec<Keyboard> {
        self.keyboards()
    }
    fn mappings(&self, keyboard: &Keyboard) -> Vec<Mapping> {
        self.mappings(keyboard)
    }
    fn set_mappings(&self, keyboard: &Keyboard, mappings: &[Mapping]) -> bool {
        self.set_mappings(keyboard, mappings)
    }
}

pub(super) struct Remapper {
    system: Option<HidSystem>,
    journal: Journal,
    pub(super) mapping: Option<Mapping>,
    pub(super) saw_karabiner_conflict: bool,
}

impl Remapper {
    pub(super) fn new(path: PathBuf) -> Self {
        Self {
            system: None,
            journal: Journal {
                path,
                boot: boot_session_id(),
            },
            mapping: None,
            saw_karabiner_conflict: false,
        }
    }

    fn system(&mut self) -> Option<&HidSystem> {
        if self.system.is_none() {
            self.system = HidSystem::new();
        }
        self.system.as_ref()
    }

    pub(super) fn snapshot(&mut self) -> Vec<(Keyboard, Vec<Mapping>)> {
        let Some(system) = self.system() else {
            return Vec::new();
        };
        system
            .keyboards()
            .into_iter()
            .map(|keyboard| {
                let mappings = system.mappings(&keyboard);
                (keyboard, mappings)
            })
            .collect()
    }

    pub(super) fn has_journal(&self) -> bool {
        self.journal.path.try_exists().unwrap_or(true)
    }

    /// Call while holding the instance lock, including cleanup and connection callbacks.
    pub(super) fn apply(&mut self, mapping: Option<Mapping>) -> (bool, bool) {
        self.mapping = mapping;
        let result = self.reconcile(None);
        self.sync_observer();
        result
    }

    pub(super) fn clear_mapping(&mut self) {
        self.mapping = None;
        self.sync_observer();
    }

    pub(super) fn connected(&mut self, id: u64) {
        self.reconcile(Some(id));
        self.sync_observer();
    }

    fn sync_observer(&mut self) {
        let observe = self.mapping.is_some() || self.has_journal();
        if let Some(system) = &mut self.system {
            system.set_observing(observe);
        }
    }

    fn reconcile(&mut self, connected: Option<u64>) -> (bool, bool) {
        if self.mapping.is_none() && !self.has_journal() {
            return (true, false);
        }
        self.system();
        let (Some(system), Some(boot)) = (self.system.as_ref(), self.journal.boot.as_ref()) else {
            return (false, false);
        };
        let records = match self.journal.read(boot) {
            Ok(records) => records,
            Err(error) => {
                log::warn!("Could not read the Hyper Key recovery journal: {error}");
                return (false, false);
            }
        };
        let (success, changed, conflict) =
            reconcile(system, &self.journal.path, records, self.mapping, connected);
        if connected.is_none() {
            self.saw_karabiner_conflict = conflict;
        } else {
            self.saw_karabiner_conflict |= conflict;
        }
        (success, changed)
    }
}

struct Journal {
    path: PathBuf,
    boot: Option<String>,
}

impl Journal {
    fn read(&self, boot: &str) -> io::Result<Recovery> {
        match std::fs::read_to_string(&self.path) {
            Ok(text) => {
                let recovery: Recovery = serde_json::from_str(&text)?;
                if recovery.boot_session_id == boot {
                    return Ok(recovery);
                }
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
        Ok(Recovery {
            boot_session_id: boot.into(),
            keyboards: BTreeMap::new(),
        })
    }
}

fn save(path: &Path, records: &Recovery) -> io::Result<()> {
    if records.keyboards.is_empty() {
        return match std::fs::remove_file(path) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            result => result,
        };
    }
    let folder = path
        .parent()
        .ok_or_else(|| io::Error::other("missing journal directory"))?;
    std::fs::create_dir_all(folder)?;
    let mut temporary = tempfile::NamedTempFile::new_in(folder)?;
    temporary.write_all(records.encode().as_bytes())?;
    temporary.as_file().sync_all()?;
    temporary.persist(path)?;
    Ok(())
}

fn reconcile(
    system: &impl Keyboards,
    path: &Path,
    mut records: Recovery,
    mapping: Option<Mapping>,
    connected: Option<u64>,
) -> (bool, bool, bool) {
    let keyboards: Vec<_> = system
        .keyboards()
        .into_iter()
        .filter(|keyboard| connected.is_none_or(|id| keyboard.id == id))
        .collect();
    let mut failed = 0;
    let mut changed = false;
    let mut conflict = false;
    for keyboard in &keyboards {
        let existing = system.mappings(keyboard);
        let saved = records.keyboards.get(&keyboard.id).cloned();
        let owned = saved.as_ref().and_then(|saved| saved.owned(&existing));
        let original = saved
            .as_ref()
            .map_or(&[][..], |saved| saved.original.as_slice());
        if let Some(mapping) = mapping
            && is_karabiner_keyboard(&keyboard.name)
        {
            conflict |= match owned {
                Some(owned) => mapping.conflicts(&owned.restoring(original, &existing)),
                None => mapping.conflicts(&existing),
            };
        }
        match update(
            system,
            path,
            &mut records,
            keyboard,
            mapping,
            &existing,
            (saved, owned),
        ) {
            Ok(updated) => changed |= updated,
            Err(error) => {
                log::warn!("Could not reconcile a Hyper Key keyboard: {error}");
                failed += 1;
            }
        }
    }
    let succeeded = if mapping.is_none() {
        records.keyboards.is_empty() && failed == 0
    } else {
        keyboards.is_empty() || failed < keyboards.len()
    };
    (succeeded, changed, conflict)
}

fn update(
    system: &impl Keyboards,
    path: &Path,
    records: &mut Recovery,
    keyboard: &Keyboard,
    mapping: Option<Mapping>,
    existing: &[Mapping],
    (saved, owned): (Option<SavedMapping>, Option<Mapping>),
) -> io::Result<bool> {
    let id = keyboard.id;
    let Some(mapping) = mapping else {
        if let (Some(owned), Some(saved)) = (owned, &saved) {
            set(
                system,
                keyboard,
                &owned.restoring(&saved.original, existing),
            )?;
        }
        if records.keyboards.remove(&id).is_some() {
            save(path, records)?;
        }
        return Ok(owned.is_some());
    };
    if mapping.is_only_mapping_in(existing) {
        if let Some(saved) = saved {
            if owned.is_some() {
                records.keyboards.insert(
                    id,
                    SavedMapping {
                        installed: mapping,
                        pending: None,
                        ..saved
                    },
                );
            } else {
                records.keyboards.remove(&id);
            }
            save(path, records)?;
        }
        return Ok(false);
    }
    let original = match (owned, &saved) {
        (Some(_), Some(saved)) => saved.original.clone(),
        _ => existing
            .iter()
            .copied()
            .filter(|entry| entry.source == mapping.source)
            .collect(),
    };
    // Persist both possible owned routes before the write so a process exit on either side is safe.
    records.keyboards.insert(
        id,
        SavedMapping {
            original: original.clone(),
            installed: owned.unwrap_or(mapping),
            pending: owned.map(|_| mapping),
        },
    );
    save(path, records)?;
    if let Err(error) = set(system, keyboard, &mapping.replacing(existing)) {
        if let Some(saved) = saved {
            records.keyboards.insert(id, saved);
        } else {
            records.keyboards.remove(&id);
        }
        save(path, records)?;
        return Err(error);
    }
    records.keyboards.insert(
        id,
        SavedMapping {
            original,
            installed: mapping,
            pending: None,
        },
    );
    // The pre-write journal still owns this mapping if the final write fails.
    if let Err(error) = save(path, records) {
        log::warn!("Could not finish the Hyper Key journal update: {error}");
    }
    Ok(true)
}

fn set(system: &impl Keyboards, keyboard: &Keyboard, values: &[Mapping]) -> io::Result<()> {
    if system.set_mappings(keyboard, values) {
        Ok(())
    } else {
        Err(io::Error::other("macOS refused to remap the keyboard"))
    }
}

fn boot_session_id() -> Option<String> {
    let name = c"kern.bootsessionuuid";
    let mut size = 0;
    // SAFETY: a null old buffer asks sysctl for its size; there is no new value.
    if unsafe {
        libc::sysctlbyname(
            name.as_ptr(),
            std::ptr::null_mut(),
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    } != 0
        || size == 0
    {
        return None;
    }
    let mut bytes = vec![0_u8; size];
    // SAFETY: the buffer is writable for size bytes and the call only reads the sysctl.
    let status = unsafe {
        libc::sysctlbyname(
            name.as_ptr(),
            bytes.as_mut_ptr().cast(),
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    };
    (status == 0)
        .then(|| {
            std::ffi::CStr::from_bytes_until_nul(&bytes)
                .ok()?
                .to_str()
                .ok()
                .map(str::to_owned)
        })
        .flatten()
}

#[cfg(test)]
#[path = "remap_tests.rs"]
mod tests;
