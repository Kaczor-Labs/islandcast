// Ported from Tinycast, Tinycast/Features/Snippets/Model/SnippetsStore.swift,
// ea30b309809b1337a7716c4239a28a119d831fc5, AGPL-3.0-or-later.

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
    kFSEventStreamEventIdSinceNow,
};

/// Seconds the stream gathers changes before reporting them, so a burst of writes reloads once.
const QUIET: f64 = 0.15;

type Handler = Mutex<Box<dyn FnMut(Result<(), WatchError>) + Send>>;

/// What the stream's callback reads: the watched folder and the caller's handler.
struct Context {
    folder: PathBuf,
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
        let failed = |message: String| WatchError {
            folder: folder.to_owned(),
            message,
        };
        // FSEvents reports resolved paths, such as /private/var for /var.
        let resolved = folder
            .canonicalize()
            .map_err(|error| failed(error.to_string()))?;
        let path = CFString::from_str(&resolved.to_string_lossy());
        let paths = CFArray::from_objects(&[&*path]);
        let info = Box::into_raw(Box::new(Context {
            folder: resolved,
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
    _: NonNull<FSEventStreamEventFlags>,
    _: NonNull<FSEventStreamEventId>,
) {
    // SAFETY: FSEvents supplies count valid paths for this callback. The context stays alive
    // until after invalidation, and the serial queue runs one callback at a time.
    let (context, paths) = unsafe {
        (
            &*info.cast::<Context>(),
            std::slice::from_raw_parts(paths.cast::<*const libc::c_char>().as_ptr(), count),
        )
    };
    // The stream also sees subfolders; like the source, only the folder and its own entries count.
    let changed = paths.iter().any(|&path| {
        // SAFETY: Each path in the default callback array is a NUL-terminated C string.
        let path = Path::new(std::ffi::OsStr::from_bytes(
            unsafe { CStr::from_ptr(path) }.to_bytes(),
        ));
        path == context.folder || path.parent() == Some(&context.folder)
    });
    if changed && let Ok(mut on_change) = context.on_change.lock() {
        on_change(Ok(()));
    }
}
#[cfg(test)]
mod tests {
    use std::sync::mpsc;
    use std::time::Duration;

    use super::SnippetWatch;

    /// The longest the system may take to report a change; a passing run returns far sooner.
    const DELIVERY: Duration = Duration::from_secs(5);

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
