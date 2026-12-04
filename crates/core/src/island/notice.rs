// Behaviour from Tinycast (https://github.com/abue-ammar/tinycast), commit
// fa0347111a49e004c6fe2ea2f0491eb41c5d1b1b, Tinycast/Features/Island/Model/IslandNoticeQueue.swift:
// notices stack newest on top, only the top one shows, a repost keeps its place and restarts its
// dwell, and the notice under one that ends shows again. AGPL-3.0-or-later.
//
// Changed in the port: the queue holds the two notices Islandcast has, each in a panel of its own.
// A notice under another keeps its dwell running, where the source pauses it, so a covered
// Clipboard line does not come back stale. The top notice's dwell also runs while the pointer
// is over it and while it cannot be seen, where the source stops it
// (Tinycast/Features/Island/UI/IslandPresenter.swift:250-256, IslandNoticeQueue.swift:51-55):
// pausing would need a pointer observer that lives as long as the notice. A new top notice is
// not announced to VoiceOver, where the source posts an announcement
// (IslandPresenter.swift:258-263).

//! The notices under the island: what they hang from and which one shows.

use std::time::Duration;

use crate::Rect;

/// The space between a notice and the surface above it.
pub const GAP: f64 = 8.0;

/// A notice with a panel of its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Notice {
    Clipboard,
    Taildrop,
}

/// What a notice hangs from, the first there is: the open launcher's frame at its current
/// height, the Settings window, the resting pill.
pub fn anchor(pill: Option<Rect>, launcher: Option<Rect>, settings: Option<Rect>) -> Option<Rect> {
    launcher.or(settings).or(pill)
}

/// A notice `width` by `height` points, centred under `anchor`.
pub fn under(anchor: Rect, width: f64, height: f64) -> Rect {
    Rect {
        x: (anchor.x + (anchor.width - width) / 2.0).floor(),
        y: anchor.y - GAP - height,
        width,
        height,
    }
}

/// The notices that are up, oldest first, each with when its dwell ends.
#[derive(Clone, Debug, Default)]
pub struct Stack(Vec<(Notice, Option<Duration>)>);

impl Stack {
    /// Puts `notice` up at `now` for `dwell`, or until it is ended. One already up keeps its
    /// place and starts its dwell again.
    pub fn post(&mut self, notice: Notice, dwell: Option<Duration>, now: Duration) {
        let deadline = dwell.map(|dwell| now + dwell);
        match self.0.iter_mut().find(|(posted, _)| *posted == notice) {
            Some(entry) => entry.1 = deadline,
            None => self.0.push((notice, deadline)),
        }
    }

    pub fn end(&mut self, notice: Notice) {
        self.0.retain(|(posted, _)| *posted != notice);
    }

    /// Takes down every notice whose dwell is over at `now`.
    pub fn expire(&mut self, now: Duration) {
        self.0
            .retain(|(_, deadline)| deadline.is_none_or(|deadline| now < deadline));
    }

    /// The notice that shows: the newest one up.
    pub fn shown(&self) -> Option<Notice> {
        self.0.last().map(|(notice, _)| *notice)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::launcher::PANEL_WIDTH;

    const PILL: Rect = Rect {
        x: 912.0,
        y: 1056.0,
        width: 96.0,
        height: 24.0,
    };
    const SETTINGS: Rect = Rect {
        x: 500.0,
        y: 300.0,
        width: 900.0,
        height: 700.0,
    };
    const SECONDS: fn(f32) -> Duration = Duration::from_secs_f32;

    #[test]
    fn a_notice_follows_the_launcher_as_it_changes_size() {
        let bar = PILL.grown_from_top(PANEL_WIDTH, 56.0);
        let list = PILL.grown_from_top(PANEL_WIDTH, 475.0);
        let place = |launcher| {
            let anchor = anchor(Some(PILL), launcher, Some(SETTINGS)).expect("an anchor");
            under(anchor, 360.0, 32.0)
        };
        // Just under the compact bar, then just under the list it grew into.
        assert_eq!(place(Some(bar)).y, 1080.0 - 56.0 - GAP - 32.0);
        assert_eq!(place(Some(list)).y, 1080.0 - 475.0 - GAP - 32.0);
        assert_eq!(place(Some(list)).x, 780.0);
        // The open launcher comes before a Settings window that is also showing.
        assert_eq!(place(Some(bar)), under(bar, 360.0, 32.0));
        assert_eq!(place(None), under(SETTINGS, 360.0, 32.0));
        assert_eq!(anchor(Some(PILL), None, None), Some(PILL));
        assert_eq!(anchor(None, None, None), None);
    }

    #[test]
    fn two_notices_in_a_row_show_one_at_a_time_newest_first() {
        let mut stack = Stack::default();
        stack.post(Notice::Taildrop, None, SECONDS(0.0));
        stack.post(Notice::Clipboard, Some(SECONDS(2.0)), SECONDS(1.0));
        assert_eq!(stack.shown(), Some(Notice::Clipboard));
        // Taildrop's progress is a repost: it stays under the Clipboard line.
        stack.post(Notice::Taildrop, None, SECONDS(1.5));
        assert_eq!(stack.shown(), Some(Notice::Clipboard));
        stack.end(Notice::Clipboard);
        assert_eq!(stack.shown(), Some(Notice::Taildrop));
        stack.end(Notice::Taildrop);
        assert_eq!(stack.shown(), None);
    }

    #[test]
    fn a_notice_fades_when_its_dwell_is_over_and_a_repost_starts_it_again() {
        let mut stack = Stack::default();
        stack.post(Notice::Taildrop, None, SECONDS(0.0));
        stack.post(Notice::Clipboard, Some(SECONDS(2.0)), SECONDS(0.0));
        stack.post(Notice::Clipboard, Some(SECONDS(2.0)), SECONDS(1.0));
        // The first post's timer finds the dwell restarted.
        stack.expire(SECONDS(2.0));
        assert_eq!(stack.shown(), Some(Notice::Clipboard));
        stack.expire(SECONDS(3.0));
        assert_eq!(
            stack.shown(),
            Some(Notice::Taildrop),
            "the one under returns"
        );
        stack.expire(SECONDS(60.0));
        assert_eq!(stack.shown(), Some(Notice::Taildrop), "no dwell, no end");
    }
}
