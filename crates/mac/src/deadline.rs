use std::{cell::RefCell, time::Duration};

use block2::RcBlock;
use dispatch2::{
    _dispatch_source_type_timer, DispatchObject, DispatchQueue, DispatchRetained, DispatchSource,
    DispatchTime,
};

pub(crate) struct Deadline(DispatchRetained<DispatchSource>);

impl Deadline {
    pub(crate) fn after(delay: Duration, work: impl FnOnce() + Send + 'static) -> Self {
        // SAFETY: Timer sources require a zero handle and mask. Work runs on the main queue.
        let source = unsafe {
            DispatchSource::new(
                (&raw const _dispatch_source_type_timer).cast_mut(),
                0,
                0,
                Some(DispatchQueue::main()),
            )
        };
        let work = RefCell::new(Some(work));
        let handler = RcBlock::new(move || {
            if let Some(work) = work.take() {
                work();
            }
        });
        // SAFETY: Dispatch copies the block, then only runs it serially on the main queue.
        unsafe { source.set_event_handler_with_block(RcBlock::as_ptr(&handler)) };
        let start = DispatchTime::try_from(delay).unwrap_or(DispatchTime::FOREVER);
        source.set_timer(start, u64::MAX, 0);
        source.activate();
        Self(source)
    }
}

impl Drop for Deadline {
    fn drop(&mut self) {
        self.0.cancel();
    }
}

use std::{
    collections::BTreeMap,
    marker::PhantomData,
    rc::Rc,
    sync::atomic::{AtomicU64, Ordering},
};

type LocalWork = Box<dyn FnOnce()>;

thread_local! {
    static LOCAL_WAKES: RefCell<BTreeMap<u64, LocalWork>> = const { RefCell::new(BTreeMap::new()) };
}
static NEXT_WAKE: AtomicU64 = AtomicU64::new(1);

/// One cancellable deadline for a main-thread window continuation.
pub struct MainWake {
    id: u64,
    _deadline: Deadline,
    _main: PhantomData<Rc<()>>,
}

impl MainWake {
    /// Calls work on the main thread once. Dropping the wake cancels it.
    pub fn after(delay: Duration, work: impl FnOnce() + 'static) -> Self {
        crate::main_thread();
        let id = NEXT_WAKE.fetch_add(1, Ordering::Relaxed);
        LOCAL_WAKES.with_borrow_mut(|tasks| tasks.insert(id, Box::new(work)));
        let deadline = Deadline::after(delay, move || {
            if let Some(work) = LOCAL_WAKES.with_borrow_mut(|tasks| tasks.remove(&id)) {
                work();
            }
        });
        Self {
            id,
            _deadline: deadline,
            _main: PhantomData,
        }
    }
}

impl Drop for MainWake {
    fn drop(&mut self) {
        LOCAL_WAKES.with_borrow_mut(|tasks| tasks.remove(&self.id));
    }
}
