// Ported from Tinycast, Tinycast/Features/Snippets/Model/SnippetsStore.swift,
// ea30b309809b1337a7716c4239a28a119d831fc5, AGPL-3.0-or-later.

use std::collections::BTreeSet;
use std::ffi::{CStr, c_void};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::ptr::NonNull;
use std::sync::Mutex;

use dispatch2::{DispatchQueue, DispatchQueueAttr};
use objc2_core_foundation::{CFArray, CFString};
use objc2_core_services::{
    ConstFSEventStreamRef, FSEventStreamContext, FSEventStreamCreate, FSEventStreamEventFlags,
    FSEventStreamEventId, FSEventStreamInvalidate, FSEventStreamRef, FSEventStreamRelease,
    FSEventStreamSetDispatchQueue, FSEventStreamStart, FSEventStreamStop,
    kFSEventStreamCreateFlagFileEvents, kFSEventStreamCreateFlagWatchRoot,
    kFSEventStreamEventFlagEventIdsWrapped, kFSEventStreamEventFlagMustScanSubDirs,
    kFSEventStreamEventFlagRootChanged, kFSEventStreamEventFlagUnmount,
    kFSEventStreamEventIdSinceNow,
};

/// Seconds the stream gathers changes before reporting them, so a burst of writes reloads once.
const QUIET: f64 = 0.15;

type Handler = Mutex<Box<dyn FnMut(Result<(), WatchError>) + Send>>;

/// What the stream's callback reads: the watched folder and the caller's handler.
struct Context {
    folder: PathBuf,
    linked_paths: Vec<PathBuf>,
    on_change: Handler,
}

/// A nonrecursive watch that reloads snippets after the folder settles.
///
/// An FSEvents stream on a dispatch queue of its own: nothing runs until the folder changes.
pub struct SnippetWatch(FSEventStreamRef);

impl std::fmt::Debug for SnippetWatch {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("SnippetWatch")
            .finish_non_exhaustive()
    }
}

/// A watcher error can trigger a full reload or a caller-controlled restart.
#[derive(Debug)]
pub struct WatchError {
    /// Watched directory.
    pub folder: PathBuf,
    /// Diagnostic from the filesystem watcher.
    pub message: String,
}

impl std::fmt::Display for WatchError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            formatter,
            "could not watch {}: {}",
            self.folder.display(),
            self.message
        )
    }
}

impl std::error::Error for WatchError {}

impl SnippetWatch {
    /// Watch one directory on a background queue; drop the watch to stop it.
    pub fn start(
        folder: &Path,
        on_change: impl FnMut(Result<(), WatchError>) + Send + 'static,
    ) -> Result<Self, WatchError> {
        // FSEvents reports resolved paths, such as /private/var for /var.
        let resolved = folder.canonicalize().map_err(|error| WatchError {
            folder: folder.to_owned(),
            message: error.to_string(),
        })?;
        Self::start_with_linked_paths(&resolved, &[], on_change)
    }

    /// Watch a resolved library folder and exact paths used by its linked files.
    pub fn start_with_linked_paths(
        folder: &Path,
        linked_paths: &[PathBuf],
        on_change: impl FnMut(Result<(), WatchError>) + Send + 'static,
    ) -> Result<Self, WatchError> {
        let failed = |message: String| WatchError {
            folder: folder.to_owned(),
            message,
        };
        let roots: BTreeSet<_> = std::iter::once(folder)
            .chain(linked_paths.iter().filter_map(|path| path.parent()))
            .collect();
        let paths: Vec<_> = roots
            .into_iter()
            .map(|path| CFString::from_str(&path.to_string_lossy()))
            .collect();
        let path_refs: Vec<_> = paths.iter().map(|path| &**path).collect();
        let paths = CFArray::from_objects(&path_refs);
        let info = Box::into_raw(Box::new(Context {
            folder: folder.to_owned(),
            linked_paths: linked_paths.to_vec(),
            on_change: Mutex::new(Box::new(on_change)),
        }));
        let mut context = FSEventStreamContext {
            version: 0,
            info: info.cast(),
            retain: None,
            release: Some(release),
            copyDescription: None,
        };
        let queue = DispatchQueue::new("com.islandcast.snippets.watch", DispatchQueueAttr::SERIAL);
        // SAFETY: The stream takes a CFString array and owns the context after creation; the
        // default callback receives the documented array of NUL-terminated paths.
        unsafe {
            let stream = FSEventStreamCreate(
                None,
                Some(receive),
                &mut context,
                paths.as_opaque(),
                kFSEventStreamEventIdSinceNow,
                QUIET,
                kFSEventStreamCreateFlagFileEvents | kFSEventStreamCreateFlagWatchRoot,
            );
            if stream.is_null() {
                drop(Box::from_raw(info));
                return Err(failed("the event stream could not be created".into()));
            }
            FSEventStreamSetDispatchQueue(stream, Some(&queue));
            if !FSEventStreamStart(stream) {
                FSEventStreamInvalidate(stream);
                FSEventStreamRelease(stream);
                return Err(failed("the event stream could not start".into()));
            }
            Ok(Self(stream))
        }
    }
}

impl Drop for SnippetWatch {
    fn drop(&mut self) {
        // SAFETY: This object uniquely owns its started stream. Invalidation also stops callbacks.
        unsafe {
            FSEventStreamStop(self.0);
            FSEventStreamInvalidate(self.0);
            FSEventStreamRelease(self.0);
        }
    }
}

unsafe extern "C-unwind" fn release(info: *const c_void) {
    // SAFETY: The stream releases the Box transferred to it by start exactly once.
    unsafe { drop(Box::from_raw(info.cast::<Context>().cast_mut())) };
}

unsafe extern "C-unwind" fn receive(
    _: ConstFSEventStreamRef,
    info: *mut c_void,
    count: usize,
    paths: NonNull<c_void>,
    flags: NonNull<FSEventStreamEventFlags>,
    _: NonNull<FSEventStreamEventId>,
) {
    // SAFETY: FSEvents supplies count valid paths for this callback. The context stays alive
    // until after invalidation, and the serial queue runs one callback at a time.
    let (context, paths, flags) = unsafe {
        (
            &*info.cast::<Context>(),
            std::slice::from_raw_parts(paths.cast::<*const libc::c_char>().as_ptr(), count),
            std::slice::from_raw_parts(flags.as_ptr(), count),
        )
    };
    let lost = flags.iter().any(|&flag| {
        flag & (kFSEventStreamEventFlagRootChanged
            | kFSEventStreamEventFlagEventIdsWrapped
            | kFSEventStreamEventFlagUnmount)
            != 0
    });
    let changed = flags
        .iter()
        .any(|&flag| flag & kFSEventStreamEventFlagMustScanSubDirs != 0)
        || paths.iter().any(|&path| {
            // SAFETY: Each path in the default callback array is a NUL-terminated C string.
            let path = Path::new(std::ffi::OsStr::from_bytes(
                unsafe { CStr::from_ptr(path) }.to_bytes(),
            ));
            path == context.folder
                || path.parent() == Some(&context.folder)
                || context.linked_paths.iter().any(|target| path == target)
        });
    if (lost || changed)
        && let Ok(mut on_change) = context.on_change.lock()
    {
        let result = if lost {
            Err(WatchError {
                folder: context.folder.clone(),
                message: "the filesystem watch needs to restart".into(),
            })
        } else {
            Ok(())
        };
        on_change(result);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;
    use std::time::Duration;

    use super::{Context, NonNull, Path, SnippetWatch, receive};
    use islandcast_core::text_items::snippets::Snippets;
    use objc2_core_services::kFSEventStreamEventFlagUnmount;

    /// The longest the system may take to report a change; a passing run returns far sooner.
    const DELIVERY: Duration = Duration::from_secs(5);

    #[test]
    fn reports_a_linked_file_edit_outside_the_library() {
        let temp = tempfile::tempdir().unwrap();
        let folder = temp.path().join("library");
        let external = temp.path().join("external.md");
        std::fs::create_dir(&folder).unwrap();
        std::fs::write(&external, "before").unwrap();
        std::os::unix::fs::symlink(&external, folder.join("linked.md")).unwrap();
        let (sender, changes) = mpsc::channel();
        let library = Snippets::open(&folder).unwrap();
        let (_, paths) = library.list_with_linked_paths().unwrap();
        let _watch =
            SnippetWatch::start_with_linked_paths(library.folder(), &paths, move |result| {
                let _ = sender.send(result.is_ok());
            })
            .unwrap();

        std::fs::write(&external, "after").unwrap();
        assert_eq!(changes.recv_timeout(DELIVERY), Ok(true));
    }

    #[test]
    fn reports_a_lost_watch_when_a_volume_unmounts() {
        let (sender, changes) = mpsc::channel();
        let mut context = Context {
            folder: Path::new("/test-volume/library").to_owned(),
            linked_paths: Vec::new(),
            on_change: std::sync::Mutex::new(Box::new(move |result| sender.send(result).unwrap())),
        };
        let mut path = c"/test-volume".as_ptr();
        let mut flags = kFSEventStreamEventFlagUnmount;
        let mut id = 0;
        // SAFETY: The callback reads a live context and one valid path, flag, and event ID.
        unsafe {
            receive(
                std::ptr::null(),
                NonNull::from(&mut context).cast().as_ptr(),
                1,
                NonNull::from(&mut path).cast(),
                NonNull::from(&mut flags),
                NonNull::from(&mut id),
            );
        }
        assert!(
            changes
                .try_recv()
                .expect("unmount reports a lost watch")
                .is_err()
        );
    }

    #[test]
    fn reports_a_lost_watch_when_the_root_moves() {
        let temp = tempfile::tempdir().unwrap();
        let folder = temp.path().join("library");
        std::fs::create_dir(&folder).unwrap();
        let (sender, changes) = mpsc::channel();
        let _watch = SnippetWatch::start(&folder, move |result| {
            let _ = sender.send(result);
        })
        .unwrap();

        std::fs::rename(&folder, temp.path().join("moved")).unwrap();
        assert!(changes.recv_timeout(DELIVERY).unwrap().is_err());
    }

    #[test]
    fn reports_a_new_file_and_then_an_edit_to_it() {
        let folder = std::env::temp_dir().join(format!("snippet-watch-{}", std::process::id()));
        std::fs::create_dir_all(&folder).expect("create the watched folder");
        let (sender, changes) = mpsc::channel();
        let _watch = SnippetWatch::start(&folder, move |result| {
            let _ = sender.send(result.is_ok());
        })
        .expect("the watch starts");
        let file = folder.join("snippet.json");
        std::fs::write(&file, "one").expect("write a snippet");
        assert_eq!(changes.recv_timeout(DELIVERY), Ok(true), "a new file");
        // Let the debounced burst from the first write finish before the edit.
        while changes.recv_timeout(Duration::from_millis(500)).is_ok() {}
        std::fs::write(&file, "two, longer").expect("edit the snippet");
        assert_eq!(changes.recv_timeout(DELIVERY), Ok(true), "an edit");
        let _ = std::fs::remove_dir_all(&folder);
    }
}
