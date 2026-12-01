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
pub struct NoticeStack(Vec<(Notice, Duration)>);

impl NoticeStack {
    /// Puts a new result in front of the current notice.
    pub fn push(&mut self, notice: Notice) {
        let dwell = notice.dwell();
        self.0.push((notice, dwell));
    }

    /// Returns the notice that currently has the island's result slot.
    pub fn visible(&self) -> Option<&Notice> {
        self.0.last().map(|(notice, _)| notice)
    }

    /// Spends time only on the notice the island displayed during this interval.
    pub fn advance(&mut self, elapsed: Duration) {
        if let Some((_, remaining)) = self.0.last_mut() {
            *remaining = remaining.saturating_sub(elapsed);
            if remaining.is_zero() {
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
    fn only_the_front_notice_spends_its_remaining_dwell() {
        let mut notices = NoticeStack::default();
        notices.push(Notice {
            text: "Saved a.txt".into(),
            failure: false,
        });
        notices.advance(Duration::from_secs(2));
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
