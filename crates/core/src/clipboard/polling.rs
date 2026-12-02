use std::time::Duration;

use super::{Backlog, Pace, history_pace};

/// The GUI session state at installation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Session {
    Active,
    Inactive,
}

/// Settings, system and timer events that change clipboard polling.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HistoryPollEvent {
    Enable,
    Disable,
    SessionWake,
    SessionResigned,
    Activity,
    ScreenWake,
    LauncherOpened,
    Tick {
        since_input: Duration,
        backlog: Backlog,
    },
    InputMonitorsUnavailable,
}

/// Capture and timer work requested by the polling policy.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HistoryPollAction {
    /// Read the initial version and start the timer.
    Baseline,
    /// Remove polling resources and discard the baseline.
    Stop,
    /// Remove polling resources, preserving the baseline for session wake.
    Suspend,
    /// Resume capture, check the version once and start the timer.
    ResumeSession,
    /// Remove the input monitors, check the version once and start the timer.
    Wake,
    Check,
    /// Check the version a final time before arming input monitors and stopping the timer.
    CheckAndRest,
}

/// The clipboard polling lifecycle, independent of the timer and input monitors.
#[derive(Clone, Copy, Debug)]
pub struct HistoryPolling {
    session: Session,
    phase: Phase,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Disabled,
    WaitingForSession,
    Suspended,
    Polling { woke_at: Option<Duration> },
    Resting,
}

impl HistoryPolling {
    /// Starts with capture disabled in the given GUI session.
    pub fn new(session: Session) -> Self {
        Self {
            session,
            phase: Phase::Disabled,
        }
    }

    /// Processes one event at a time elapsed from a fixed monotonic origin.
    #[must_use]
    pub fn advance(&mut self, event: HistoryPollEvent, now: Duration) -> Option<HistoryPollAction> {
        use HistoryPollAction as Action;
        use HistoryPollEvent as Event;
        use Phase::{Disabled, Polling, Resting, Suspended, WaitingForSession};

        match event {
            Event::SessionWake => self.session = Session::Active,
            Event::SessionResigned => self.session = Session::Inactive,
            _ => {}
        }
        let polling = Polling { woke_at: None };
        let resumed = Polling { woke_at: Some(now) };
        let (phase, action) = match (self.phase, event) {
            (Disabled, Event::Enable) if self.session == Session::Active => {
                (polling, Some(Action::Baseline))
            }
            (Disabled, Event::Enable) => (WaitingForSession, None),
            (WaitingForSession, Event::SessionWake) => (resumed, Some(Action::Baseline)),
            (Polling { .. } | Resting | Suspended, Event::Disable) => {
                (Disabled, Some(Action::Stop))
            }
            (WaitingForSession, Event::Disable) => (Disabled, None),
            (Polling { .. } | Resting, Event::SessionResigned) => {
                (Suspended, Some(Action::Suspend))
            }
            (Suspended, Event::SessionWake) => (resumed, Some(Action::ResumeSession)),
            (
                Resting,
                Event::Activity | Event::ScreenWake | Event::SessionWake | Event::LauncherOpened,
            ) => (resumed, Some(Action::Wake)),
            (
                Polling { woke_at },
                Event::Tick {
                    since_input,
                    backlog,
                },
            ) => {
                let quiet = woke_at.map_or(since_input, |wake| {
                    since_input.min(now.saturating_sub(wake))
                });
                match history_pace(quiet, backlog) {
                    Pace::Poll => (self.phase, Some(Action::Check)),
                    Pace::Rest => (Resting, Some(Action::CheckAndRest)),
                }
            }
            (Resting, Event::InputMonitorsUnavailable) => (polling, None),
            _ => return None,
        };
        self.phase = phase;
        action
    }
}

#[cfg(test)]
mod tests {
    use super::HistoryPollAction::*;
    use super::HistoryPollEvent::*;
    use super::*;
    use crate::clipboard::HISTORY_REST_AFTER;

    #[test]
    fn history_polls_only_when_active_and_checks_once_on_wake() {
        let quiet = HISTORY_REST_AFTER;
        let active = Tick {
            since_input: quiet - Duration::from_millis(1),
            backlog: Backlog::Clear,
        };
        let idle = Tick {
            since_input: quiet,
            backlog: Backlog::Clear,
        };
        let pending = Tick {
            since_input: quiet,
            backlog: Backlog::Pending,
        };

        for wake in [Activity, ScreenWake, LauncherOpened, SessionWake] {
            let mut polling = HistoryPolling::new(Session::Active);
            assert_eq!(polling.advance(Enable, Duration::ZERO), Some(Baseline));
            assert_eq!(polling.advance(active, quiet), Some(Check));
            assert_eq!(polling.advance(pending, quiet), Some(Check));
            assert_eq!(polling.advance(idle, quiet), Some(CheckAndRest));
            assert_eq!(polling.advance(idle, quiet), None);
            assert_eq!(polling.advance(wake, quiet), Some(Wake), "{wake:?}");
            assert_eq!(polling.advance(wake, quiet), None);
            assert_eq!(
                polling.advance(idle, quiet + Duration::from_millis(500)),
                Some(Check),
                "the system idle clock can still be stale just after {wake:?}"
            );
            assert_eq!(polling.advance(idle, quiet + quiet), Some(CheckAndRest));
            assert_eq!(
                polling.advance(InputMonitorsUnavailable, quiet + quiet),
                None
            );
            assert_eq!(polling.advance(active, quiet + quiet), Some(Check));
        }

        let mut polling = HistoryPolling::new(Session::Inactive);
        assert_eq!(polling.advance(Enable, Duration::ZERO), None);
        assert_eq!(polling.advance(LauncherOpened, quiet), None);
        assert_eq!(polling.advance(SessionWake, quiet), Some(Baseline));
        assert_eq!(polling.advance(idle, quiet + quiet), Some(CheckAndRest));
        assert_eq!(
            polling.advance(SessionResigned, quiet + quiet),
            Some(Suspend)
        );
        assert_eq!(polling.advance(ScreenWake, quiet + quiet), None);
        assert_eq!(polling.advance(active, quiet + quiet), None);
        assert_eq!(
            polling.advance(SessionWake, quiet + quiet),
            Some(ResumeSession)
        );
        assert_eq!(polling.advance(SessionWake, quiet + quiet), None);
        assert_eq!(polling.advance(active, quiet + quiet), Some(Check));
        assert_eq!(
            polling.advance(SessionResigned, quiet + quiet),
            Some(Suspend)
        );
        assert_eq!(polling.advance(Disable, quiet + quiet), Some(Stop));
        assert_eq!(polling.advance(SessionWake, quiet + quiet), None);
        assert_eq!(polling.advance(Enable, quiet + quiet), Some(Baseline));
    }
}
