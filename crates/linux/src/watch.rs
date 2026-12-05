//! Folder change notices from one nonblocking `inotify` descriptor, for the Launcher's
//! `applications` folders and the script commands folder. A folder that does not exist yet is
//! watched through its nearest existing parent and reported once it appears.

use std::collections::BTreeSet;
use std::io::{self, ErrorKind};
use std::mem::MaybeUninit;
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, OwnedFd, RawFd};
use std::path::{Path, PathBuf};

use rustix::fs::inotify::{self, CreateFlags, ReadFlags, WatchFlags};
use rustix::io::Errno;

/// Watched folders. Read it when its descriptor is readable.
#[derive(Debug)]
pub struct Watch {
    fd: OwnedFd,
    targets: Vec<Target>,
}

#[derive(Debug)]
struct Target {
    path: PathBuf,
    wd: i32,
    /// The watch is on `path` itself, not on a parent waiting for it.
    present: bool,
}

/// Tries per `arm` while levels keep changing under it.
const MAX_ATTEMPTS: usize = 64;
/// The descriptor of a folder that could not be watched; the kernel never hands it out.
const UNARMED: i32 = -1;

fn mask() -> WatchFlags {
    WatchFlags::CREATE
        | WatchFlags::DELETE
        | WatchFlags::MOVED_FROM
        | WatchFlags::MOVED_TO
        | WatchFlags::CLOSE_WRITE
        | WatchFlags::ATTRIB
        | WatchFlags::DELETE_SELF
        | WatchFlags::MOVE_SELF
        | WatchFlags::ONLYDIR
}

impl Watch {
    /// # Errors
    ///
    /// The kernel refuses another `inotify` instance.
    pub fn new() -> io::Result<Self> {
        Ok(Self {
            fd: inotify::init(CreateFlags::CLOEXEC | CreateFlags::NONBLOCK)?,
            targets: Vec::new(),
        })
    }

    /// Watches the folder `dir`, which may not exist yet. `drain` reports it by this path.
    ///
    /// # Errors
    ///
    /// `dir` or its nearest existing parent is not a folder, or the watch limit is reached.
    pub fn add(&mut self, dir: &Path) -> io::Result<()> {
        if dir.exists() && !dir.is_dir() {
            return Err(io::Error::new(ErrorKind::NotADirectory, "not a folder"));
        }
        let (wd, present) = self.arm(dir)?;
        self.targets.push(Target {
            path: dir.to_owned(),
            wd,
            present,
        });
        Ok(())
    }

    /// Watches `dir` or, while it is missing or not a folder, its nearest parent folder.
    /// Looks again when a level appears, disappears or turns into a file between the check
    /// and the watch, so no creation is missed and no race fails the call.
    fn arm(&self, dir: &Path) -> io::Result<(i32, bool)> {
        let mut passed = Vec::new();
        let mut armed = Err(io::Error::new(ErrorKind::NotFound, "no folder to watch"));
        for _ in 0..MAX_ATTEMPTS {
            let Some(base) = dir.ancestors().find(|path| path.is_dir()) else {
                break;
            };
            let wd = match inotify::add_watch(&self.fd, base, mask()) {
                Ok(wd) => wd,
                Err(Errno::NOENT | Errno::NOTDIR) => continue,
                Err(error) => {
                    armed = Err(error.into());
                    break;
                }
            };
            if base == dir {
                armed = Ok((wd, true));
                break;
            }
            let next = dir.ancestors().find(|path| path.parent() == Some(base));
            if !next.is_some_and(Path::is_dir) {
                armed = Ok((wd, false));
                break;
            }
            passed.push(wd);
        }
        let kept = armed.as_ref().ok().map(|(wd, _)| *wd);
        // A parent left behind on the way down would wake the host for unrelated changes.
        for wd in passed {
            if Some(wd) != kept && self.targets.iter().all(|target| target.wd != wd) {
                let _ = inotify::remove_watch(&self.fd, wd);
            }
        }
        armed
    }

    /// The watched folders that changed since the last call, each once and in `add` order,
    /// without waiting. A folder that appeared or went away counts as changed.
    ///
    /// # Errors
    ///
    /// Read errors, and errors re-arming a folder that was removed and created again.
    pub fn drain(&mut self) -> io::Result<Vec<PathBuf>> {
        let mut changed = BTreeSet::new();
        let mut rearm = false;
        let mut buffer = [MaybeUninit::<u8>::uninit(); 8192];
        let mut reader = inotify::Reader::new(&self.fd, &mut buffer);
        loop {
            let event = match reader.next() {
                Ok(event) => event,
                Err(Errno::AGAIN) => break,
                Err(Errno::INTR) => continue,
                Err(error) => return Err(error.into()),
            };
            let flags = event.events();
            if flags.contains(ReadFlags::QUEUE_OVERFLOW) {
                changed.extend(0..self.targets.len());
                rearm = true;
                continue;
            }
            let gone = flags
                .intersects(ReadFlags::DELETE_SELF | ReadFlags::MOVE_SELF | ReadFlags::IGNORED);
            for (index, target) in self.targets.iter().enumerate() {
                if target.wd != event.wd() {
                    continue;
                }
                if target.present {
                    changed.insert(index);
                    rearm |= gone;
                } else {
                    rearm = true;
                }
            }
        }
        if rearm {
            changed.extend(self.rearm()?);
        }
        Ok(changed
            .into_iter()
            .map(|index| self.targets[index].path.clone())
            .collect())
    }

    /// Moves every watch to the deepest existing level. Returns the folders that appeared.
    fn rearm(&mut self) -> io::Result<Vec<usize>> {
        let before: BTreeSet<i32> = self.targets.iter().map(|target| target.wd).collect();
        let mut appeared = Vec::new();
        let mut failed = None;
        for index in 0..self.targets.len() {
            // One folder that cannot be watched leaves the others armed.
            let (wd, present) = self.arm(&self.targets[index].path).unwrap_or_else(|error| {
                failed.get_or_insert(error);
                (UNARMED, false)
            });
            let target = &mut self.targets[index];
            if present != target.present {
                appeared.push(index);
            }
            (target.wd, target.present) = (wd, present);
        }
        let after: BTreeSet<i32> = self.targets.iter().map(|target| target.wd).collect();
        for wd in before.difference(&after) {
            // A watch the kernel already dropped answers EINVAL; nothing is left to remove.
            let _ = inotify::remove_watch(&self.fd, *wd);
        }
        failed.map_or(Ok(appeared), Err)
    }
}

impl AsFd for Watch {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.fd.as_fd()
    }
}

impl AsRawFd for Watch {
    fn as_raw_fd(&self) -> RawFd {
        self.fd.as_raw_fd()
    }
}

#[cfg(test)]
mod tests;
