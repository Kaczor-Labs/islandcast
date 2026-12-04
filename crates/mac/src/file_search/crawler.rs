// Ported from Tinycast v0.17.0 (c2690533874e22df6bef89e8288b2e4e246bc258), AGPL-3.0-or-later.
// Tinycast/Features/FileSearch/{Helper/FileIndexHelper,Service/FileIndexCrawler}.swift.

use std::collections::HashMap;
use std::ffi::CStr;
use std::fs::OpenOptions;
use std::io;
use std::ops::Range;
use std::os::fd::AsRawFd;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Condvar, Mutex};
use std::time::{Duration, Instant};

use islandcast_core::file_search::Policy;
use islandcast_core::file_search::snapshot::Child;

use super::ignores::Ignores;

const CRAWL_BUFFER: usize = 256 * 1024;
const WATCH_BUFFER: usize = 64 * 1024;
const ATTR_CMN_ERROR: u32 = 0x2000_0000;
const DIR_MNTSTATUS_TRIGGER: u32 = 2;
const VDIR: u32 = 2;
const DATALESS_POLICY: libc::c_int = 3;
const THREAD_SCOPE: libc::c_int = 1;
const DISABLE_MATERIALIZATION: libc::c_int = 1;

unsafe extern "C" {
    fn getiopolicy_np(policy: libc::c_int, scope: libc::c_int) -> libc::c_int;
    fn setiopolicy_np(policy: libc::c_int, scope: libc::c_int, value: libc::c_int) -> libc::c_int;
}

pub(super) struct NoMaterialization(libc::c_int);

impl NoMaterialization {
    pub fn enter() -> Self {
        // SAFETY: Darwin's public policy constants affect only the calling thread.
        unsafe {
            let previous = getiopolicy_np(DATALESS_POLICY, THREAD_SCOPE);
            setiopolicy_np(DATALESS_POLICY, THREAD_SCOPE, DISABLE_MATERIALIZATION);
            Self(previous)
        }
    }
}

impl Drop for NoMaterialization {
    fn drop(&mut self) {
        if self.0 >= 0 {
            // SAFETY: Restore the same thread policy read by enter().
            unsafe { setiopolicy_np(DATALESS_POLICY, THREAD_SCOPE, self.0) };
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct ListedChild<'a> {
    pub name: &'a str,
    pub directory: bool,
    pub modified: u32,
    pub prior: i32,
}

impl ListedChild<'_> {
    pub fn into_owned(self) -> Child {
        Child {
            name: self.name.to_owned(),
            directory: self.directory,
            modified: self.modified,
            prior: self.prior,
        }
    }
}

impl<'a> From<&'a Child> for ListedChild<'a> {
    fn from(child: &'a Child) -> Self {
        Self {
            name: &child.name,
            directory: child.directory,
            modified: child.modified,
            prior: child.prior,
        }
    }
}

#[derive(Default)]
pub(super) struct DirectoryListing {
    names: String,
    entries: Vec<(Range<usize>, bool, u32, i32)>,
}

impl DirectoryListing {
    pub fn push(&mut self, child: ListedChild<'_>) {
        let start = self.names.len();
        self.names.push_str(child.name);
        self.entries.push((
            start..self.names.len(),
            child.directory,
            child.modified,
            child.prior,
        ));
    }

    pub fn sort(&mut self) {
        let names = &self.names;
        self.entries
            .sort_unstable_by(|left, right| names[left.0.clone()].cmp(&names[right.0.clone()]));
        self.entries
            .dedup_by(|left, right| names[left.0.clone()] == names[right.0.clone()]);
    }

    pub fn iter(&self) -> impl Iterator<Item = ListedChild<'_>> {
        self.entries
            .iter()
            .map(|(range, directory, modified, prior)| ListedChild {
                name: &self.names[range.clone()],
                directory: *directory,
                modified: *modified,
                prior: *prior,
            })
    }
}

pub(super) struct Lister {
    buffer: Vec<u8>,
    ignores: Ignores,
}

impl Lister {
    pub fn new(policy: &Policy) -> Self {
        Self::with_buffer(policy, CRAWL_BUFFER)
    }

    pub fn watch(policy: &Policy) -> Self {
        Self::with_buffer(policy, WATCH_BUFFER)
    }

    fn with_buffer(policy: &Policy, bytes: usize) -> Self {
        Self {
            buffer: vec![0; bytes],
            ignores: Ignores::new(policy),
        }
    }

    pub fn list(&mut self, folder: &Path, policy: &Policy) -> io::Result<DirectoryListing> {
        let mut children = DirectoryListing::default();
        self.scan(folder, policy, |child| children.push(child))?;
        children.sort();
        Ok(children)
    }

    fn list_for_crawl(&mut self, folder: &Path, policy: &Policy) -> io::Result<Vec<Child>> {
        let mut children = Vec::new();
        self.scan(folder, policy, |child| children.push(child.into_owned()))?;
        children.sort_unstable_by(|left, right| left.name.cmp(&right.name));
        Ok(children)
    }

    fn scan(
        &mut self,
        folder: &Path,
        policy: &Policy,
        mut add: impl FnMut(ListedChild<'_>),
    ) -> io::Result<()> {
        let _no_downloads = NoMaterialization::enter();
        let directory = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC)
            .open(folder)?;
        let mut attrs = libc::attrlist {
            bitmapcount: libc::ATTR_BIT_MAP_COUNT,
            reserved: 0,
            commonattr: libc::ATTR_CMN_RETURNED_ATTRS
                | ATTR_CMN_ERROR
                | libc::ATTR_CMN_NAME
                | libc::ATTR_CMN_OBJTYPE
                | libc::ATTR_CMN_MODTIME,
            volattr: 0,
            dirattr: libc::ATTR_DIR_MOUNTSTATUS,
            fileattr: 0,
            forkattr: 0,
        };
        let parent_prior = policy.directory_prior(folder);
        loop {
            // SAFETY: The descriptor is open and both pointers address writable storage for
            // the complete Darwin request and bounded output buffer.
            let count = unsafe {
                libc::getattrlistbulk(
                    directory.as_raw_fd(),
                    (&raw mut attrs).cast(),
                    self.buffer.as_mut_ptr().cast(),
                    self.buffer.len(),
                    0,
                )
            };
            if count < 0 {
                let error = io::Error::last_os_error();
                if error.kind() == io::ErrorKind::Interrupted {
                    continue;
                }
                return Err(error);
            }
            if count == 0 {
                break;
            }
            let mut records = self.buffer.as_slice();
            for _ in 0..count {
                let len = read_u32(records, 0).unwrap_or_default() as usize;
                let Some((record, rest)) = records.split_at_checked(len).filter(|_| len >= 24)
                else {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "invalid bulk directory record",
                    ));
                };
                records = rest;
                let Some((name, directory, modified)) = parse(record) else {
                    continue;
                };
                let Ok(text) = name.to_str() else {
                    continue;
                };
                let hidden = text.starts_with('.');
                if (hidden && !policy.include_hidden)
                    || self.ignores.excludes(name, || folder.join(text))
                {
                    continue;
                }
                let name = text;
                let prior = if directory {
                    policy.directory_prior(&folder.join(name))
                } else if hidden {
                    parent_prior.min(1)
                } else {
                    parent_prior
                };
                add(ListedChild {
                    name,
                    directory,
                    modified,
                    prior,
                });
            }
        }
        Ok(())
    }
}

fn parse(record: &[u8]) -> Option<(&CStr, bool, u32)> {
    let common = read_u32(record, 4)?;
    let dir = read_u32(record, 16)?;
    let mut cursor: usize = 24;
    if common & ATTR_CMN_ERROR != 0 {
        cursor += 4;
    }
    if common & libc::ATTR_CMN_NAME == 0 {
        return None;
    }
    let offset = read_u32(record, cursor)? as i32;
    let length = read_u32(record, cursor + 4)? as usize;
    let start = cursor.checked_add_signed(offset as isize)?;
    let name = CStr::from_bytes_with_nul(record.get(start..start.checked_add(length)?)?).ok()?;
    if name.is_empty() || name == c"." || name == c".." || name.to_bytes().contains(&b'/') {
        return None;
    }
    cursor += 8;
    let directory = if common & libc::ATTR_CMN_OBJTYPE != 0 {
        let kind = read_u32(record, cursor)?;
        cursor += 4;
        kind == VDIR
    } else {
        false
    };
    let modified = if common & libc::ATTR_CMN_MODTIME != 0 {
        let seconds = i64::from_ne_bytes(record.get(cursor..cursor + 8)?.try_into().ok()?);
        cursor += 16;
        seconds.clamp(0, i64::from(u32::MAX)) as u32
    } else {
        0
    };
    if dir & libc::ATTR_DIR_MOUNTSTATUS != 0
        && read_u32(record, cursor)? & (libc::DIR_MNTSTATUS_MNTPOINT | DIR_MNTSTATUS_TRIGGER) != 0
    {
        return None;
    }
    Some((name, directory, modified))
}

fn read_u32(record: &[u8], cursor: usize) -> Option<u32> {
    Some(u32::from_ne_bytes(
        record.get(cursor..cursor + 4)?.try_into().ok()?,
    ))
}

#[derive(Default)]
struct Crawl {
    pending: Vec<PathBuf>,
    busy: usize,
    listings: HashMap<PathBuf, Vec<Child>>,
    count: usize,
}

pub(super) fn crawl(
    policy: &Policy,
    roots: Vec<PathBuf>,
    cancelled: impl Fn() -> bool + Sync,
    progress: impl Fn(usize) + Sync,
) -> HashMap<PathBuf, Vec<Child>> {
    let crawl = Mutex::new(Crawl {
        pending: roots,
        ..Crawl::default()
    });
    let available = std::thread::available_parallelism()
        .map_or(1, usize::from)
        .min(8);
    let signal = Condvar::new();
    std::thread::scope(|scope| {
        for _ in 0..available {
            scope.spawn(|| {
                let _io_policy = NoMaterialization::enter();
                let mut lister = Lister::new(policy);
                let mut report = Instant::now();
                loop {
                    if cancelled() {
                        return;
                    }
                    let path = {
                        let state = crawl.lock().expect("file crawl lock");
                        let mut state = signal
                            .wait_while(state, |state| state.pending.is_empty() && state.busy != 0)
                            .expect("file crawl lock");
                        let Some(path) = state.pending.pop() else {
                            return;
                        };
                        state.busy += 1;
                        path
                    };
                    let children = lister.list_for_crawl(&path, policy).unwrap_or_default();
                    let mut state = crawl.lock().expect("file crawl lock");
                    let pending = children
                        .iter()
                        .filter(|child| child.directory)
                        .map(|child| path.join(&child.name));
                    state.pending.extend(pending);
                    state.count += children.len();
                    state.listings.insert(path, children);
                    state.busy -= 1;
                    signal.notify_all();
                    let count = state.count;
                    drop(state);
                    if report.elapsed() >= Duration::from_millis(100) {
                        progress(count);
                        report = Instant::now();
                    }
                }
            });
        }
    });
    let state = crawl.into_inner().expect("file crawl lock");
    progress(state.count);
    state.listings
}

#[cfg(test)]
mod tests {
    use super::*;
    use islandcast_core::file_search::Preferences;

    #[test]
    fn watcher_retains_a_smaller_scanner_and_listing_names_share_one_buffer() {
        let policy = Policy::new(&Preferences::default(), "/".into());
        assert_eq!(Lister::watch(&policy).buffer.len(), 64 * 1024);
        let mut listing = DirectoryListing::default();
        for name in ["three", "one"] {
            listing.push(ListedChild {
                name,
                directory: false,
                modified: 0,
                prior: 0,
            });
        }
        listing.sort();
        assert_eq!(
            listing.iter().map(|entry| entry.name).collect::<Vec<_>>(),
            ["one", "three"]
        );
        assert_eq!(listing.names, "threeone");
    }
}
