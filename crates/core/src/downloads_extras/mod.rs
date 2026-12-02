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

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// A cancellation signal shared between dispatch and its worker.
#[derive(Clone, Debug, Default)]
pub struct Cancellation(Arc<AtomicBool>);

impl Cancellation {
    /// Signals the worker and any child processes it owns.
    pub fn cancel(&self) {
        self.0.store(true, Ordering::Release);
    }

    /// Identifies notifications from the same reservation, even across cloned handles.
    pub fn same(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }

    /// Reports whether the operation was cancelled.
    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Acquire)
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
