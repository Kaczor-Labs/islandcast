// Ported to Rust on 2026-12-01 from Tinycast (AGPL-3.0-or-later).
// Tinycast/Features/WindowManagement/Service/WindowMover.swift @ 9d19a6e507efb49ab1796a47711ecf0f8acae6dc
// Tinycast/Features/WindowManagement/Model/WindowActionMemory.swift @ 9d19a6e507efb49ab1796a47711ecf0f8acae6dc
// Tinycast/Features/WindowManagement/Service/AXWindowAccess.swift @ 247092d7a44cec4ea52eb8e320b9cc183116409a

use std::fmt::Debug;
use std::time::Duration;

use crate::Rect;

use super::geometry::{History, Placement, PlacementKind, place, rounded};
use super::{
    ActionId, BuiltIn, ExitFullscreen, Settings, SpaceDirection, StoreError, WindowBackend,
    WindowLink, WindowState, WindowStore,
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
    Invoked,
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
    settings: Settings,
    memory: WindowMemory,
    phase: Phase,
}

#[derive(Clone, Copy, Debug)]
struct WindowMemory {
    original: Rect,
    was_fullscreen: bool,
    applied: Rect,
    is_fullscreen: bool,
    tile: Option<BuiltIn>,
}

impl WindowMemory {
    fn new(state: WindowState) -> Self {
        let fullscreen = state.fullscreen == Some(true);
        Self {
            original: state.frame,
            was_fullscreen: fullscreen,
            applied: state.frame,
            is_fullscreen: fullscreen,
            tile: None,
        }
    }

    fn matches(self, state: WindowState) -> bool {
        if state.fullscreen == Some(true) {
            return self.is_fullscreen;
        }
        let (expected, observed) = (self.applied, state.frame);
        [
            expected.x - observed.x,
            expected.y - observed.y,
            expected.width - observed.width,
            expected.height - observed.height,
        ]
        .into_iter()
        .all(|delta| delta.abs() <= FRAME_TOLERANCE)
    }

    fn history(self) -> History {
        History {
            restore: Some(self.original),
            tile: self.tile,
        }
    }
}

/// Runs commands and owns their cancellable, command-scoped fullscreen continuations.
#[derive(Debug)]
pub struct WindowRunner<W> {
    pending: Vec<Pending<W>>,
    memory: Vec<(W, WindowMemory)>,
    sequence: u64,
}

impl<W> Default for WindowRunner<W> {
    fn default() -> Self {
        Self {
            pending: Vec::new(),
            memory: Vec::new(),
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

        if let PlacementKind::BuiltIn(command) = action
            && let Some(direction) = SpaceDirection::for_command(command)
        {
            return Ok(if system.switch_space(direction) {
                RunOutcome::Invoked
            } else {
                RunOutcome::Ignored
            });
        }

        let Some(window) = system.target(focus) else {
            return Ok(RunOutcome::Ignored);
        };
        self.pending.retain(|entry| entry.window != window);
        let observed = self
            .memory
            .iter()
            .find(|(target, _)| *target == window)
            .map(|(_, record)| *record);
        // Like the source, Toggle Fullscreen reads only the fullscreen state, before any geometry.
        if matches!(action, PlacementKind::BuiltIn(BuiltIn::ToggleFullscreen)) {
            let fullscreen = system.fullscreen(&window) == Some(true);
            let result = if fullscreen {
                system.exit_fullscreen(&window)
            } else {
                system.enter_fullscreen(&window)
            };
            if result == ExitFullscreen::Unavailable {
                return Ok(RunOutcome::Ignored);
            }
            if let Some(record) = observed {
                self.remember(
                    window,
                    WindowMemory {
                        is_fullscreen: !fullscreen,
                        ..record
                    },
                );
            }
            return Ok(RunOutcome::Invoked);
        }
        let screens = system.screens();
        let Some(state) = system.state(&window) else {
            return Ok(RunOutcome::Ignored);
        };
        let mut memory = observed
            .filter(|record| record.matches(state))
            .unwrap_or_else(|| WindowMemory::new(state));
        let fullscreen = state.fullscreen == Some(true);
        let restore = matches!(action, PlacementKind::BuiltIn(BuiltIn::Restore));
        if restore && observed.is_none() {
            return Ok(RunOutcome::Ignored);
        }
        if restore && memory.was_fullscreen {
            if fullscreen || system.enter_fullscreen(&window) == ExitFullscreen::Unavailable {
                return Ok(RunOutcome::Ignored);
            }
            self.remember(
                window,
                WindowMemory {
                    is_fullscreen: true,
                    tile: None,
                    ..memory
                },
            );
            return Ok(RunOutcome::Invoked);
        }
        // The source checks a writable position in `apply`, after any fullscreen exit settles.
        memory.was_fullscreen |= fullscreen;
        let Some(placement) = place(
            action,
            state.frame,
            &screens,
            f64::from(settings.gap),
            settings,
            memory.history(),
        ) else {
            return Ok(RunOutcome::Ignored);
        };
        if !fullscreen {
            return Ok(self.apply_and_remember(system, window, state, &placement, memory));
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
            settings,
            memory,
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
        let placed = system.state(&entry.window).and_then(|state| {
            let placement = place(
                entry.action,
                state.frame,
                &screens,
                f64::from(entry.settings.gap),
                entry.settings,
                entry.memory.history(),
            )?;
            Some((state, placement))
        });
        let reenter = matches!(
            entry.action,
            PlacementKind::BuiltIn(BuiltIn::NextDisplay | BuiltIn::PreviousDisplay)
        );
        if reenter {
            // The source re-enters fullscreen even when the settled read or the move fails.
            // The window handle moves into memory only after the fullscreen request has used it.
            let applied = placed.and_then(|(state, placement)| {
                let actual = apply(system, &entry.window, state, &placement)?;
                Some((state, placement, actual))
            });
            let reentered = system.enter_fullscreen(&entry.window) != ExitFullscreen::Unavailable;
            let Some((state, placement, actual)) = applied else {
                return RunOutcome::Ignored;
            };
            self.remember(
                entry.window,
                WindowMemory {
                    applied: actual,
                    is_fullscreen: reentered,
                    tile: placement.tile,
                    ..entry.memory
                },
            );
            outcome(actual, state.frame)
        } else if let Some((state, placement)) = placed {
            self.apply_and_remember(system, entry.window, state, &placement, entry.memory)
        } else {
            RunOutcome::Ignored
        }
    }

    /// Drops handles for commands that no longer have a pending fullscreen continuation.
    pub fn retain_pending<T>(&self, tasks: &mut Vec<(Wakeup, T)>) {
        tasks.retain(|(wakeup, _)| {
            self.pending
                .iter()
                .any(|entry| entry.wakeup.id == wakeup.id)
        });
    }

    /// A disabled feature discards any outstanding geometry changes.
    pub fn cancel_pending(&mut self) {
        self.pending.clear();
    }

    fn apply_and_remember(
        &mut self,
        system: &mut impl WindowBackend<Window = W>,
        window: W,
        state: WindowState,
        placement: &Placement,
        memory: WindowMemory,
    ) -> RunOutcome {
        let Some(actual) = apply(system, &window, state, placement) else {
            return RunOutcome::Ignored;
        };
        self.remember(
            window,
            WindowMemory {
                applied: actual,
                is_fullscreen: false,
                tile: placement.tile,
                ..memory
            },
        );
        outcome(actual, state.frame)
    }

    fn remember(&mut self, window: W, memory: WindowMemory) {
        const CAPACITY: usize = 64;
        self.memory.retain(|(target, _)| *target != window);
        if self.memory.len() == CAPACITY {
            self.memory.remove(0);
        }
        self.memory.push((window, memory));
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
) -> Option<Rect> {
    if !state.can_move {
        return None;
    }
    if !placement.resizes {
        return system
            .set_position(window, placement.frame.x, placement.frame.y)
            .then(|| system.frame(window).unwrap_or(state.frame));
    }
    let can_resize = system.can_resize(window);
    let target = if can_resize {
        placement.frame
    } else {
        placement.constrained(state.frame.width, state.frame.height)
    };
    let _resize = can_resize.then(|| system.prepare_resize(window));
    let used_atomic_frame = match system.set_frame(window, rounded(target)) {
        Some(true) => true,
        Some(false) => return None,
        None if !can_resize => {
            if !system.set_position(window, target.x.round(), target.y.round()) {
                return None;
            }
            return Some(system.frame(window).unwrap_or(state.frame));
        }
        None => {
            system.set_size(window, target.width, target.height);
            if !system.set_position(window, target.x, target.y) {
                system.set_size(window, state.frame.width, state.frame.height);
                return None;
            }
            system.set_size(window, target.width, target.height);
            false
        }
    };
    // AX can stop answering after a successful write. Use the same fallback as the source.
    let Some(mut actual) = system.frame(window) else {
        return Some(target);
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
    Some(actual)
}

fn outcome(frame: Rect, previous: Rect) -> RunOutcome {
    if frame == previous {
        RunOutcome::Ignored
    } else {
        RunOutcome::Applied(frame)
    }
}
