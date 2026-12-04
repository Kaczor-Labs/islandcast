// Ported from Tinycast v0.17.0 (c2690533874e22df6bef89e8288b2e4e246bc258), AGPL-3.0-or-later.
// Tinycast/Features/FileSearch/Service/FileSystemWatcher.swift.

use std::collections::BTreeMap;
use std::ffi::{CStr, c_void};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::ptr::NonNull;

use dispatch2::{DispatchQueue, DispatchQueueAttr};
use objc2_core_foundation::{CFArray, CFRetained, CFString};
use objc2_core_services::{
    ConstFSEventStreamRef, FSEventStreamContext, FSEventStreamCreate, FSEventStreamEventFlags,
    FSEventStreamEventId, FSEventStreamInvalidate, FSEventStreamRef, FSEventStreamRelease,
    FSEventStreamSetDispatchQueue, FSEventStreamSetExclusionPaths, FSEventStreamStart,
    FSEventStreamStop, kFSEventStreamCreateFlagNoDefer, kFSEventStreamCreateFlagWatchRoot,
    kFSEventStreamEventFlagEventIdsWrapped, kFSEventStreamEventFlagHistoryDone,
    kFSEventStreamEventFlagMount, kFSEventStreamEventFlagMustScanSubDirs,
    kFSEventStreamEventFlagRootChanged, kFSEventStreamEventFlagUnmount,
};

pub(super) enum Events {
    Folders(BTreeMap<PathBuf, bool>),
    Unmount(PathBuf),
    Mount(PathBuf),
    Rebuild,
}

type Handler = Box<dyn Fn(Events) + Send + Sync>;

pub struct Watcher(FSEventStreamRef);

impl Watcher {
    pub(super) fn start(
        roots: &[PathBuf],
        exclusions: &[PathBuf],
        event: u64,
        handler: Handler,
    ) -> Option<Self> {
        let paths = path_array(roots);
        let exclusions = path_array(exclusions);
        let info = Box::into_raw(Box::new(handler));
        let mut context = FSEventStreamContext {
            version: 0,
            info: info.cast(),
            retain: None,
            release: Some(release),
            copyDescription: None,
        };
        let queue = DispatchQueue::new(
            "com.islandcast.file-search.events",
            DispatchQueueAttr::SERIAL,
        );
        // SAFETY: The stream uses a CFString array and owns the handler after successful creation.
        // The default callback receives the documented array of NUL-terminated paths.
        unsafe {
            let stream = FSEventStreamCreate(
                None,
                Some(receive),
                &mut context,
                paths.as_opaque(),
                event,
                1.0,
                kFSEventStreamCreateFlagNoDefer | kFSEventStreamCreateFlagWatchRoot,
            );
            if stream.is_null() {
                drop(Box::from_raw(info));
                return None;
            }
            // Ignored folders under ~/Library are written to at idle; FSEvents then skips them.
            if !exclusions.is_empty()
                && !FSEventStreamSetExclusionPaths(stream, exclusions.as_opaque())
            {
                log::warn!("Could not exclude ignored folders from file search events");
            }
            FSEventStreamSetDispatchQueue(stream, Some(&queue));
            if !FSEventStreamStart(stream) {
                FSEventStreamInvalidate(stream);
                FSEventStreamRelease(stream);
                return None;
            }
            Some(Self(stream))
        }
    }
}

fn path_array(paths: &[PathBuf]) -> CFRetained<CFArray<CFString>> {
    let paths: Vec<_> = paths
        .iter()
        .map(|path| CFString::from_str(&path.to_string_lossy()))
        .collect();
    CFArray::from_objects(&paths.iter().map(|path| &**path).collect::<Vec<_>>())
}

impl Drop for Watcher {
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
    unsafe { drop(Box::from_raw(info.cast::<Handler>().cast_mut())) };
}

unsafe extern "C-unwind" fn receive(
    _: ConstFSEventStreamRef,
    info: *mut c_void,
    count: usize,
    paths: NonNull<c_void>,
    flags: NonNull<FSEventStreamEventFlags>,
    _: NonNull<FSEventStreamEventId>,
) {
    // SAFETY: FSEvents supplies count valid paths and flags for this callback. The context
    // remains retained until after invalidation and the dispatch queue serializes its calls.
    let (handler, paths, flags) = unsafe {
        (
            &*info.cast::<Handler>(),
            std::slice::from_raw_parts(paths.cast::<*const libc::c_char>().as_ptr(), count),
            std::slice::from_raw_parts(flags.as_ptr(), count),
        )
    };
    let mut folders = BTreeMap::new();
    let mut rebuild = false;
    for (&path, &flags) in paths.iter().zip(flags) {
        if flags & kFSEventStreamEventFlagHistoryDone != 0 {
            continue;
        }
        // SAFETY: Each path in the default callback array is a NUL-terminated C string.
        let path = unsafe { CStr::from_ptr(path) };
        let path: PathBuf = Path::new(std::ffi::OsStr::from_bytes(path.to_bytes()))
            .components()
            .collect();
        if flags & kFSEventStreamEventFlagUnmount != 0 {
            handler(Events::Unmount(path));
            continue;
        }
        if flags & kFSEventStreamEventFlagMount != 0 {
            handler(Events::Mount(path));
            continue;
        }
        if flags & (kFSEventStreamEventFlagRootChanged | kFSEventStreamEventFlagEventIdsWrapped)
            != 0
        {
            rebuild = true;
            continue;
        }
        let recursive = flags & kFSEventStreamEventFlagMustScanSubDirs != 0;
        folders
            .entry(path)
            .and_modify(|earlier| *earlier |= recursive)
            .or_insert(recursive);
    }
    if rebuild {
        handler(Events::Rebuild);
    } else if !folders.is_empty() {
        handler(Events::Folders(folders));
    }
}
