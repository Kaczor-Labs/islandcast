// Ported to Rust on 2026-12-01 from Tinycast (AGPL-3.0-or-later).
// Tinycast/Features/WindowManagement/Service/WindowMover.swift @ 9d19a6e507efb49ab1796a47711ecf0f8acae6dc
// Tinycast/Features/WindowManagement/Service/AXWindowAccess.swift @ 247092d7a44cec4ea52eb8e320b9cc183116409a

use std::fmt::Debug;
use std::time::Duration;

use crate::Rect;

use super::geometry::{Placement, PlacementKind, place, rounded};
use super::{
    ActionId, ExitFullscreen, StoreError, WindowBackend, WindowLink, WindowState, WindowStore,
};

const SETTLE: Duration = Duration::from_millis(750);
const POLL: Duration = Duration::from_millis(100);
const DEADLINE: Duration = Duration::from_secs(2);
const FRAME_TOLERANCE: f64 = 2.0;

/// A shared deeplink handler's authorization for this invocation.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum LinkConsent {
    #[default]
    Ask,
    Allow,
    Cancel,
}

/// A shortcut action or a validated route with an explicit authorization state.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Invocation {
    Action(ActionId),
    Link(WindowLink, LinkConsent),
}

/// A link that could not be dispatched.
#[derive(Clone, Debug, Eq, PartialEq, thiserror::Error)]
pub enum LinkError {
    #[error("Islandcast can’t open this link")]
    Unknown,
    #[error("“{title}” is turned off")]
    Disabled { title: String },
}

/// Identifies a pending continuation and the earliest monotonic time it should be resumed.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Wakeup {
    id: u64,
    pub at: Duration,
}

/// The observable result of attempting to run a window action.
#[derive(Clone, Debug, PartialEq)]
pub enum RunOutcome {
    Ignored,
    Applied(Rect),
    Pending(Wakeup),
    LinkError(LinkError),
    NeedsConsent { title: String },
}

#[derive(Clone, Copy, Debug)]
enum Phase {
    Confirm { until: Duration },
    Settle,
}

#[derive(Debug)]
struct Pending<W> {
    wakeup: Wakeup,
    window: W,
    action: PlacementKind,
    gap: f64,
    phase: Phase,
}

/// Runs commands and owns their cancellable, command-scoped fullscreen continuations.
#[derive(Debug)]
pub struct WindowRunner<W> {
    pending: Vec<Pending<W>>,
    sequence: u64,
}

impl<W> Default for WindowRunner<W> {
    fn default() -> Self {
        Self {
            pending: Vec::new(),
            sequence: 0,
        }
    }
}

impl<W: Debug + PartialEq> WindowRunner<W> {
    /// Runs a saved action or a one-off link against current or previously captured focus.
    pub fn run<B: WindowBackend<Window = W>>(
        &mut self,
        store: &WindowStore,
        system: &mut B,
        focus: Option<&B::Focus>,
        invocation: Invocation,
        clock: impl Fn() -> Duration,
    ) -> Result<RunOutcome, StoreError> {
        let link = match invocation {
            Invocation::Link(_, LinkConsent::Cancel) => return Ok(RunOutcome::Ignored),
            Invocation::Link(_, consent) => Some(consent),
            Invocation::Action(_) => None,
        };
        let (action, title) = match invocation {
            Invocation::Action(id) | Invocation::Link(WindowLink::Saved(id), _) => {
                match resolve(store, id)? {
                    Some(action) => action,
                    None if link.is_some() => return Ok(RunOutcome::LinkError(LinkError::Unknown)),
                    None => return Ok(RunOutcome::Ignored),
                }
            }
            Invocation::Link(WindowLink::OneOff(size), _) => {
                (PlacementKind::Custom(size.0), String::from("Custom Size"))
            }
        };
        let settings = store.settings()?;
        if !settings.enabled {
            return Ok(if link.is_some() {
                RunOutcome::LinkError(LinkError::Disabled { title })
            } else {
                RunOutcome::Ignored
            });
        }
        if link == Some(LinkConsent::Ask) {
            return Ok(RunOutcome::NeedsConsent { title });
        }

        let Some(window) = system.target(focus) else {
            return Ok(RunOutcome::Ignored);
        };
        self.pending.retain(|entry| entry.window != window);
        let screens = system.screens();
        let gap = f64::from(settings.gap);
        let Some(state) = system.state(&window) else {
            return Ok(RunOutcome::Ignored);
        };
        let Some(placement) = place(action, state.frame, &screens, gap) else {
            return Ok(RunOutcome::Ignored);
        };
        if state.fullscreen != Some(true) {
            return Ok(apply(system, &window, state, &placement));
        }

        let (phase, delay) = match system.exit_fullscreen(&window) {
            ExitFullscreen::Accepted => (Phase::Settle, SETTLE),
            ExitFullscreen::Unconfirmed => {
                let now = clock();
                (
                    Phase::Confirm {
                        until: now.saturating_add(DEADLINE),
                    },
                    Duration::ZERO,
                )
            }
            ExitFullscreen::Unavailable => return Ok(RunOutcome::Ignored),
        };
        self.sequence = self.sequence.wrapping_add(1);
        let wakeup = Wakeup {
            id: self.sequence,
            at: clock().saturating_add(delay),
        };
        self.pending.push(Pending {
            wakeup,
            window,
            action,
            gap,
            phase,
        });
        Ok(RunOutcome::Pending(wakeup))
    }

    /// Resumes a fullscreen command at its returned wakeup and re-reads window geometry.
    pub fn resume(
        &mut self,
        system: &mut impl WindowBackend<Window = W>,
        wakeup: Wakeup,
        clock: impl Fn() -> Duration,
    ) -> RunOutcome {
        let Some(index) = self.pending.iter().position(|entry| entry.wakeup == wakeup) else {
            return RunOutcome::Ignored;
        };
        let now = clock();
        if now < wakeup.at {
            return RunOutcome::Pending(wakeup);
        }
        let mut entry = self.pending.swap_remove(index);
        if let Phase::Confirm { until } = entry.phase {
            if now >= until {
                return RunOutcome::Ignored;
            }
            let delay = if system.fullscreen_during_transition(&entry.window) == Some(false) {
                entry.phase = Phase::Settle;
                SETTLE
            } else {
                POLL
            };
            entry.wakeup.at = clock().saturating_add(delay);
            let wakeup = entry.wakeup;
            self.pending.push(entry);
            return RunOutcome::Pending(wakeup);
        }

        let screens = system.screens();
        let Some(state) = system.state(&entry.window) else {
            return RunOutcome::Ignored;
        };
        place(entry.action, state.frame, &screens, entry.gap)
            .map_or(RunOutcome::Ignored, |placement| {
                apply(system, &entry.window, state, &placement)
            })
    }
}

fn resolve(
    store: &WindowStore,
    id: ActionId,
) -> Result<Option<(PlacementKind, String)>, StoreError> {
    Ok(match id {
        ActionId::BuiltIn(command) => {
            Some((PlacementKind::BuiltIn(command), command.title().to_owned()))
        }
        ActionId::Custom(id) => store
            .custom_size(id)?
            .map(|size| (PlacementKind::Custom(size.draft.spec), size.draft.name)),
    })
}

fn apply<W>(
    system: &mut impl WindowBackend<Window = W>,
    window: &W,
    state: WindowState,
    placement: &Placement,
) -> RunOutcome {
    if !state.can_move {
        return RunOutcome::Ignored;
    }
    let target = if state.can_resize {
        placement.frame
    } else {
        placement.constrained(state.frame.width, state.frame.height)
    };
    let _resize = state.can_resize.then(|| system.prepare_resize(window));
    let used_atomic_frame = match system.set_frame(window, rounded(target)) {
        Some(true) => true,
        Some(false) => return RunOutcome::Ignored,
        None if !state.can_resize => {
            if !system.set_position(window, target.x.round(), target.y.round()) {
                return RunOutcome::Ignored;
            }
            return outcome(system.frame(window).unwrap_or(state.frame), state.frame);
        }
        None => {
            system.set_size(window, target.width, target.height);
            if !system.set_position(window, target.x, target.y) {
                system.set_size(window, state.frame.width, state.frame.height);
                return RunOutcome::Ignored;
            }
            system.set_size(window, target.width, target.height);
            false
        }
    };
    // AX can stop answering after a successful write. Use the same fallback as the source.
    let Some(mut actual) = system.frame(window) else {
        return outcome(target, state.frame);
    };
    if !used_atomic_frame
        && ((actual.x - target.x).abs() > FRAME_TOLERANCE
            || (actual.y - target.y).abs() > FRAME_TOLERANCE)
    {
        system.set_position(window, target.x, target.y);
        actual = system.frame(window).unwrap_or(actual);
    }
    if actual.width > target.width + FRAME_TOLERANCE
        || actual.height > target.height + FRAME_TOLERANCE
    {
        let origin = placement.constrained(actual.width, actual.height);
        system.set_position(window, origin.x.round(), origin.y.round());
        actual = system.frame(window).unwrap_or(actual);
    }
    outcome(actual, state.frame)
}

fn outcome(frame: Rect, previous: Rect) -> RunOutcome {
    if frame == previous {
        RunOutcome::Ignored
    } else {
        RunOutcome::Applied(frame)
    }
}
