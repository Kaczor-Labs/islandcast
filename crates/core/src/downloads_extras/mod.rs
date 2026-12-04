//! Download and launcher-extra rules and storage, independent of the desktop.

pub mod backup;
pub mod captions;
pub mod card_syntax;
pub mod commands;
pub mod inline;
pub mod media;
pub mod queue;
pub mod scripts;
pub mod small_tools;
pub mod speech;
pub mod speech_use;
pub mod torrent;
pub mod web;

mod calculator;
mod calculator_phrases;
mod currencies;
mod dates;
mod expression;
mod number_format;
mod rate_phrases;
mod spoken_math;
mod units;
mod worded;
mod zone_names;
mod zones;

#[cfg(feature = "storage")]
mod storage;
#[cfg(feature = "storage")]
pub(crate) use storage::DATABASE;

#[cfg(feature = "storage")]
pub use storage::{Store, StoreError};

use std::fmt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

type Wake = Mutex<Option<Box<dyn FnOnce() + Send>>>;

/// A cancellation signal shared between dispatch and its worker.
#[derive(Clone, Debug, Default)]
pub struct Cancellation(Arc<CancelState>);

#[derive(Default)]
struct CancelState {
    cancelled: AtomicBool,
    inherited_group: bool,
    wakes: Mutex<Vec<Weak<Wake>>>,
}

impl fmt::Debug for CancelState {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("CancelState")
            .field("cancelled", &self.cancelled)
            .field("inherited_group", &self.inherited_group)
            .finish_non_exhaustive()
    }
}

/// Keeps one wake callback registered until it is no longer needed.
pub struct CancelWake(Arc<Wake>);

impl Drop for CancelWake {
    fn drop(&mut self) {
        self.0
            .lock()
            .expect("download cancellation callback lock")
            .take();
    }
}

impl Cancellation {
    /// Leaves child processes in the worker's supervised group.
    pub fn in_worker() -> Self {
        Self(Arc::new(CancelState {
            inherited_group: true,
            ..CancelState::default()
        }))
    }

    /// Reports whether child processes must inherit the worker group.
    pub fn inherits_group(&self) -> bool {
        self.0.inherited_group
    }

    /// Signals the worker and any child processes it owns.
    pub fn cancel(&self) {
        let wakes = {
            let mut wakes = self.0.wakes.lock().expect("download cancellation lock");
            self.0.cancelled.store(true, Ordering::Release);
            std::mem::take(&mut *wakes)
        };
        for wake in wakes.into_iter().filter_map(|wake| wake.upgrade()) {
            let callback = wake
                .lock()
                .expect("download cancellation callback lock")
                .take();
            if let Some(callback) = callback {
                callback();
            }
        }
    }

    /// Calls a wake callback once, including when cancellation preceded registration.
    pub fn on_cancel(&self, callback: impl FnOnce() + Send + 'static) -> CancelWake {
        let mut wakes = self.0.wakes.lock().expect("download cancellation lock");
        if self.is_cancelled() {
            drop(wakes);
            callback();
            return CancelWake(Arc::new(Mutex::new(None)));
        }
        let wake = Arc::new(Mutex::new(Some(
            Box::new(callback) as Box<dyn FnOnce() + Send>
        )));
        wakes.retain(|wake| wake.strong_count() > 0);
        wakes.push(Arc::downgrade(&wake));
        CancelWake(wake)
    }

    /// Identifies notifications from the same reservation, even across cloned handles.
    pub fn same(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }

    /// Reports whether the operation was cancelled.
    pub fn is_cancelled(&self) -> bool {
        self.0.cancelled.load(Ordering::Acquire)
    }
}

#[cfg(test)]
mod cancellation_tests {
    use super::Cancellation;

    #[test]
    fn cancellation_wakes_a_late_subscriber_immediately() {
        let cancellation = Cancellation::default();
        cancellation.cancel();
        let (send, receive) = std::sync::mpsc::channel();
        let _subscription = cancellation.on_cancel(move || send.send(()).unwrap());
        assert_eq!(receive.try_recv(), Ok(()));
    }
}

/// A transient island notice with a dwell that starts when it is visible.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Notice {
    pub text: String,
    pub failure: bool,
}

impl Notice {
    /// Returns the minimum visible duration for this result.
    pub fn dwell(&self) -> Duration {
        match self.text.chars().count() {
            91.. => Duration::from_secs(6),
            46.. => Duration::from_secs(4),
            _ if self.failure => Duration::from_secs(4),
            _ => Duration::from_millis(2400),
        }
    }
}

/// Transient notices ordered by appearance, with only the visible notice spending time.
#[derive(Debug, Default)]
pub struct NoticeStack(Vec<VisibleNotice>);

#[derive(Debug)]
struct VisibleNotice {
    notice: Notice,
    remaining: Duration,
    small_tool: bool,
    reveal: Option<std::path::PathBuf>,
}

impl NoticeStack {
    /// Puts a new result in front of the current notice.
    pub fn push(&mut self, notice: Notice) {
        self.push_with_reveal(notice, None);
    }

    /// Replaces the previous Small Tools result, even while the pill is covered.
    pub fn push_small_tool(&mut self, notice: Notice) {
        self.0.retain(|item| !item.small_tool);
        self.0.push(VisibleNotice {
            remaining: notice.dwell(),
            notice,
            reveal: None,
            small_tool: true,
        });
    }

    /// Retains a result's Finder target for the entire time it can be shown.
    pub fn push_with_reveal(&mut self, notice: Notice, reveal: Option<std::path::PathBuf>) {
        self.0.push(VisibleNotice {
            remaining: notice.dwell(),
            notice,
            reveal,
            small_tool: false,
        });
    }

    /// Returns the Finder target belonging to the currently visible notice.
    pub fn visible_reveal(&self) -> Option<&std::path::Path> {
        self.0.last()?.reveal.as_deref()
    }

    /// Returns the notice that currently has the island's result slot.
    pub fn visible(&self) -> Option<&Notice> {
        self.0.last().map(|item| &item.notice)
    }

    /// Returns the time the current notice still needs on screen.
    pub fn remaining(&self) -> Option<Duration> {
        self.0.last().map(|item| item.remaining)
    }

    /// Spends time only on the notice the island displayed during this interval.
    pub fn advance(&mut self, elapsed: Duration) {
        if let Some(item) = self.0.last_mut() {
            item.remaining = item.remaining.saturating_sub(elapsed);
            if item.remaining.is_zero() {
                self.0.pop();
            }
        }
    }
}

fn shorten(text: &str, limit: usize) -> String {
    if text.chars().count() > limit {
        format!("{}…", text.chars().take(limit - 1).collect::<String>())
    } else {
        text.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replaces_covered_small_tool_results_without_discarding_download_results() {
        let mut notices = NoticeStack::default();
        for text in ["First copy", "Second copy"] {
            notices.push_small_tool(Notice {
                text: text.into(),
                failure: false,
            });
        }
        notices.push(Notice {
            text: "Saved a.txt".into(),
            failure: false,
        });
        notices.push_small_tool(Notice {
            text: "Latest copy".into(),
            failure: false,
        });

        assert_eq!(notices.visible().unwrap().text, "Latest copy");
        notices.advance(Duration::from_secs(10));
        assert_eq!(notices.visible().unwrap().text, "Saved a.txt");
        notices.advance(Duration::from_secs(10));
        assert!(notices.visible().is_none());
    }

    #[test]
    fn only_the_front_notice_spends_its_remaining_dwell() {
        let mut notices = NoticeStack::default();
        notices.push(Notice {
            text: "Saved a.txt".into(),
            failure: false,
        });
        notices.advance(Duration::from_secs(2));
        assert_eq!(notices.remaining(), Some(Duration::from_millis(400)));
        notices.push(Notice {
            text: "The download failed".into(),
            failure: true,
        });
        notices.advance(Duration::from_secs(3));
        assert!(notices.visible().unwrap().failure);
        notices.advance(Duration::from_secs(1));
        assert_eq!(notices.visible().unwrap().text, "Saved a.txt");
        notices.advance(Duration::from_millis(399));
        assert!(notices.visible().is_some());
        notices.advance(Duration::from_millis(1));
        assert!(notices.visible().is_none());
    }
}
