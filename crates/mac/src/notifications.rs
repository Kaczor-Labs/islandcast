//! Block observers on a notification center that are removed when dropped.

use std::ptr::NonNull;

use block2::RcBlock;
use objc2::{rc::Retained, runtime::AnyObject};
use objc2_foundation::{
    NSNotification, NSNotificationCenter, NSNotificationName, NSOperationQueue,
};

/// Observers registered on the main queue, removed from their centers on drop.
#[derive(Debug, Default)]
pub(crate) struct Observers(Vec<(Retained<NSNotificationCenter>, Retained<AnyObject>)>);

impl Observers {
    /// Calls `callback` on the main queue for each `name` notification `center` posts.
    pub(crate) fn observe(
        &mut self,
        center: &Retained<NSNotificationCenter>,
        name: &NSNotificationName,
        callback: impl Fn(&NSNotification) + Send + Sync + 'static,
    ) {
        let block = RcBlock::new(move |note: NonNull<NSNotification>| {
            // SAFETY: The notification center lends a live notification for this callback.
            callback(unsafe { note.as_ref() });
        });
        // SAFETY: The center copies the block, whose captured state is Send and Sync.
        let token = unsafe {
            center.addObserverForName_object_queue_usingBlock(
                Some(name),
                None,
                Some(&NSOperationQueue::mainQueue()),
                &block,
            )
        };
        self.0.push((center.clone(), token.into()));
    }
}

impl Drop for Observers {
    fn drop(&mut self) {
        for (center, token) in &self.0 {
            // SAFETY: Every observer is removed from the same center that created it.
            unsafe { center.removeObserver(token) };
        }
    }
}
