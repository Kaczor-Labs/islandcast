use std::collections::BTreeSet;
use std::time::Duration;

use super::{Feature, QuitMode, Settings, Switch};

const HOLD: Duration = Duration::from_millis(800);
const DOUBLE_PRESS: Duration = Duration::from_secs(1);
const TAB: u16 = 48;
const ESCAPE: u16 = 53;
const M_FALLBACK: u16 = 46;
const Q_FALLBACK: u16 = 12;
const MISSION_CONTROL: u16 = 160;
const F3: u16 = 99;
const FINDER: &str = "com.apple.finder";

/// A frontmost process snapshot, suitable for checking a deferred action's target.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct App {
    /// The process identifier reported by the OS.
    pub pid: i32,
    /// The application bundle identifier, when present.
    pub bundle_id: Option<String>,
    /// Whether this is a regular app that can own normal windows.
    pub regular: bool,
}

impl App {
    fn same_process(&self, other: &Self) -> bool {
        self.pid == other.pid && self.bundle_id == other.bundle_id
    }

    fn is_front(&self, system: &impl System) -> bool {
        system
            .front_app()
            .is_some_and(|front| self.same_process(&front))
    }
}

/// The modifiers used by one or more rules. Caps Lock is intentionally absent.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Modifiers {
    /// Either Command key is held.
    pub command: bool,
    /// Either Shift key is held.
    pub shift: bool,
    /// Either Option key is held.
    pub option: bool,
    /// Either Control key is held.
    pub control: bool,
    /// The Function modifier is held.
    pub function: bool,
}

impl Modifiers {
    fn plain(self) -> bool {
        !self.shift && !self.option && !self.control
    }

    fn command_only(self) -> bool {
        self.command && self.plain()
    }
}

/// A keyboard event with replayed input already filtered out by the caller.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Input {
    /// A physical key-down, including system auto-repeat.
    Down {
        /// The unmodified virtual key code.
        code: u16,
        /// The modifiers recorded on this event.
        modifiers: Modifiers,
        /// Whether the OS generated this event as a repeat.
        repeat: bool,
    },
    /// A physical key-up with its current modifier state.
    Up {
        /// The virtual key code that was released.
        code: u16,
        /// The modifiers recorded on this event.
        modifiers: Modifiers,
    },
    /// A modifier-state change, even if no character key is pressed.
    Modifiers(Modifiers),
}

/// The Command characters for virtual key codes 0 through 127.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Layout {
    hide_key: u16,
    command_characters: [Option<char>; 128],
}

impl Default for Layout {
    fn default() -> Self {
        Self::new([None; 128])
    }
}

impl Layout {
    /// Uses the first lowercase Command-M and preserves per-key Command-Q fallback.
    #[must_use]
    pub fn new(command_characters: [Option<char>; 128]) -> Self {
        let hide_key = (0_u16..128)
            .find(|&code| command_characters[usize::from(code)] == Some('m'))
            .unwrap_or(M_FALLBACK);
        Self {
            hide_key,
            command_characters,
        }
    }

    fn is_quit(&self, code: u16) -> bool {
        match self
            .command_characters
            .get(usize::from(code))
            .copied()
            .flatten()
        {
            Some(character) => character.eq_ignore_ascii_case(&'q'),
            None => code == Q_FALLBACK,
        }
    }
}

/// The system operation deferred until after the input handler returns.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Action {
    /// Hide a frontmost app, or replay the original shortcut if hiding is unavailable.
    Hide {
        /// The frontmost app at the time of the press.
        target: App,
        /// The original virtual key code to replay on failure.
        code: u16,
    },
    /// Ask macOS to toggle its desktop view.
    ShowDesktop,
    /// Request ordinary termination, or replay Command-Q if the request fails.
    Quit {
        /// The app that was frontmost when confirmation started.
        target: App,
        /// The original virtual key code to replay on failure.
        code: u16,
    },
}

impl Action {
    /// Returns the setting that owns this deferred action.
    #[must_use]
    pub fn feature(&self) -> Feature {
        match self {
            Self::Hide { .. } => Feature::HideCommandM,
            Self::ShowDesktop => Feature::ShowDesktop,
            Self::Quit { .. } => Feature::QuitProtection,
        }
    }

    /// Revalidates the target and runs the action through the system boundary.
    pub fn run(self, system: &mut impl System) {
        let (target, code) = match &self {
            Self::Hide { target, code } | Self::Quit { target, code } => (target, *code),
            Self::ShowDesktop => {
                system.show_desktop();
                return;
            }
        };
        if !target.is_front(system) {
            return;
        }

        let performed = match self {
            Self::Hide { .. } if target.bundle_id.as_deref() == Some(FINDER) => {
                system.finder_has_window(target.pid)
                    && target.is_front(system)
                    && system.hide(target.pid)
            }
            Self::Hide { .. } => system.hide(target.pid),
            Self::Quit { .. } => system.terminate(target.pid),
            Self::ShowDesktop => return,
        };
        if !performed && target.is_front(system) {
            system.replay_command(target.pid, code);
        }
    }
}

/// Side effects for a validated keyboard action, supplied by macOS or a test double.
pub trait System {
    /// Reads the currently frontmost app, independent of display.
    fn front_app(&self) -> Option<App>;
    /// Checks for a visible, normal-layer Finder window outside the desktop.
    fn finder_has_window(&self, pid: i32) -> bool;
    /// Requests an app-wide hide and reports whether it was accepted.
    fn hide(&mut self, pid: i32) -> bool;
    /// Requests ordinary termination and reports whether it was accepted.
    fn terminate(&mut self, pid: i32) -> bool;
    /// Posts a tagged Command key-down and key-up to one process.
    fn replay_command(&mut self, pid: i32, code: u16);
    /// Asks the OS to toggle Show Desktop without maintaining local window state.
    fn show_desktop(&mut self);
}

/// The synchronous disposition of the original keyboard event.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Decision {
    /// Deliver the original key normally.
    Pass,
    /// Drop the original key without further action.
    Swallow,
    /// Drop the original key and run the deferred actions in registration order.
    Perform(Vec<Action>),
}

#[derive(Debug)]
struct Pending {
    code: u16,
    began: Duration,
    released: bool,
}

/// Applies the three keyboard rules using snapshots and caller-supplied monotonic timestamps.
#[derive(Debug, Default)]
pub struct Keyboard {
    settings: Settings,
    layout: Layout,
    front: Option<App>,
    own_pid: i32,
    standard_function_keys: bool,
    desktop_available: bool,
    pending: Option<Pending>,
    consumed_quit: BTreeSet<u16>,
    consumed_escape: bool,
    in_app_switcher: bool,
    last_input: Option<Duration>,
}

impl Keyboard {
    /// Starts with the given preferences and excludes the given process from Command-M hiding.
    #[must_use]
    pub fn new(settings: Settings, own_pid: i32) -> Self {
        Self {
            settings,
            own_pid,
            ..Self::default()
        }
    }

    /// Applies changes immediately and drops pending quit confirmation on a quit preference change.
    pub fn set_settings(&mut self, settings: Settings) {
        if settings.protects_quit() != self.settings.protects_quit()
            || settings.quit_mode() != self.settings.quit_mode()
        {
            self.reset();
        }
        self.settings = settings;
    }

    /// Replaces the layout and cancels confirmation against the old layout.
    pub fn set_layout(&mut self, layout: Layout) {
        if self.layout != layout {
            self.pending = None;
            self.layout = layout;
        }
    }

    /// Updates the frontmost target and cancels confirmation when its identity changes.
    pub fn set_front_app(&mut self, front: Option<App>) {
        if !matches!((&self.front, &front), (Some(old), Some(new)) if old.same_process(new)) {
            self.pending = None;
        }
        self.front = front;
    }

    /// Updates whether macOS sends the standard F3 key.
    pub fn set_standard_function_keys(&mut self, setting: Switch) {
        self.standard_function_keys = setting == Switch::On;
    }

    /// Enables interception only when the system's desktop toggle can be requested.
    pub fn set_desktop_available(&mut self, availability: Switch) {
        self.desktop_available = availability == Switch::On;
    }

    /// Clears all transient input state after tap loss or secure input.
    pub fn reset(&mut self) {
        self.pending = None;
        self.consumed_quit.clear();
        self.consumed_escape = false;
        self.in_app_switcher = false;
        self.last_input = None;
    }

    /// Returns the virtual key and one-shot monotonic deadline for an armed hold.
    #[must_use]
    pub fn hold_deadline(&self) -> Option<(u16, Duration)> {
        if self.settings.quit_mode() != QuitMode::Hold {
            return None;
        }
        let pending = self.pending.as_ref()?;
        Some((pending.code, pending.began.checked_add(HOLD)?))
    }

    /// Confirms a hold at its deadline after the caller verifies live keyboard access and key state.
    pub fn confirm_hold(&mut self, at: Duration) -> Option<Action> {
        self.accept_time(at).then_some(())?;
        let (code, deadline) = self.hold_deadline()?;
        if at < deadline {
            return None;
        }
        self.pending = None;
        self.quit_action(code)
    }

    /// Returns the disposition and any deferred action for an input event at a monotonic timestamp.
    pub fn input(&mut self, input: Input, at: Duration) -> Decision {
        if !self.accept_time(at) {
            return Decision::Pass;
        }
        let shortcuts = self.shortcut(input);
        shortcuts.then(self.quit_input(input, at))
    }

    fn shortcut(&self, input: Input) -> Decision {
        let Input::Down {
            code,
            modifiers,
            repeat,
        } = input
        else {
            return Decision::Pass;
        };
        if self.settings.switch(Feature::HideCommandM) == Switch::On
            && code == self.layout.hide_key
            && modifiers.command_only()
            && !modifiers.function
            && let Some(target) = self
                .front
                .as_ref()
                .filter(|app| app.regular && app.pid > 0 && app.pid != self.own_pid)
        {
            return if repeat {
                Decision::Swallow
            } else {
                Decision::action(Action::Hide {
                    target: target.clone(),
                    code,
                })
            };
        }
        if self.desktop_available
            && self.settings.switch(Feature::ShowDesktop) == Switch::On
            && (code == MISSION_CONTROL || code == F3 && self.standard_function_keys)
            && modifiers.plain()
            && !modifiers.command
        {
            return if repeat {
                Decision::Swallow
            } else {
                Decision::action(Action::ShowDesktop)
            };
        }
        Decision::Pass
    }

    fn accept_time(&mut self, at: Duration) -> bool {
        if self.last_input.is_some_and(|last| at < last) {
            self.reset();
            return false;
        }
        self.last_input = Some(at);
        true
    }

    fn quit_input(&mut self, input: Input, at: Duration) -> Decision {
        if !self.settings.protects_quit() {
            return Decision::Pass;
        }
        let double = self.settings.quit_mode() == QuitMode::DoublePress;
        if double
            && self
                .pending
                .as_ref()
                .and_then(|pending| pending.began.checked_add(DOUBLE_PRESS))
                .is_some_and(|deadline| at > deadline)
        {
            self.pending = None;
        }

        let modifiers = match input {
            Input::Modifiers(modifiers)
            | Input::Down { modifiers, .. }
            | Input::Up { modifiers, .. } => modifiers,
        };
        if !modifiers.command {
            self.in_app_switcher = false;
        }
        let armed = self.pending.is_some();
        if !(modifiers.plain() && (modifiers.command || double)) {
            self.pending = None;
        }

        match input {
            Input::Down { code: TAB, .. }
                if modifiers.command && modifiers.plain_except_shift() =>
            {
                self.in_app_switcher = true;
                self.pending = None;
                self.consumed_quit.clear();
                Decision::Pass
            }
            Input::Down { .. } if self.in_app_switcher => Decision::Pass,
            Input::Down { code: ESCAPE, .. } if armed || self.consumed_escape => {
                self.pending = None;
                self.consumed_escape = true;
                Decision::Swallow
            }
            Input::Down { code, .. } if self.consumed_quit.contains(&code) => Decision::Swallow,
            Input::Down { code, repeat, .. } => self.quit_down(code, repeat, modifiers, at),
            Input::Up { code: ESCAPE, .. } if std::mem::take(&mut self.consumed_escape) => {
                Decision::Swallow
            }
            Input::Up { code, .. } if self.consumed_quit.remove(&code) => {
                if let Some(pending) = self.pending.as_mut().filter(|pending| pending.code == code)
                {
                    if double {
                        pending.released = true;
                    } else {
                        let action = self.confirm_hold(at);
                        self.pending = None;
                        return action.map_or(Decision::Swallow, Decision::action);
                    }
                }
                Decision::Swallow
            }
            Input::Modifiers(_) | Input::Up { .. } => Decision::Pass,
        }
    }

    fn quit_down(
        &mut self,
        code: u16,
        repeat: bool,
        modifiers: Modifiers,
        at: Duration,
    ) -> Decision {
        if !self.layout.is_quit(code) || !modifiers.command_only() || !self.has_quit_target() {
            self.pending = None;
            return Decision::Pass;
        }
        if repeat {
            return Decision::Swallow;
        }
        self.consumed_quit.insert(code);
        if self.settings.quit_mode() == QuitMode::DoublePress
            && self
                .pending
                .as_ref()
                .is_some_and(|pending| pending.code == code && pending.released)
        {
            self.pending = None;
            return self
                .quit_action(code)
                .map_or(Decision::Swallow, Decision::action);
        }
        self.pending = Some(Pending {
            code,
            began: at,
            released: false,
        });
        Decision::Swallow
    }

    fn has_quit_target(&self) -> bool {
        self.front.as_ref().is_some_and(|app| {
            app.pid > 0 && app.bundle_id.as_ref().is_some_and(|id| !id.is_empty())
        })
    }

    fn quit_action(&self, code: u16) -> Option<Action> {
        let target = self.front.as_ref()?.clone();
        Some(Action::Quit { target, code })
    }
}

impl Modifiers {
    fn plain_except_shift(self) -> bool {
        !self.option && !self.control
    }
}

impl Decision {
    fn action(action: Action) -> Self {
        Self::Perform(vec![action])
    }

    fn then(self, other: Self) -> Self {
        match (self, other) {
            (Self::Perform(mut first), Self::Perform(second)) => {
                first.extend(second);
                Self::Perform(first)
            }
            (decision @ Self::Perform(_), _) | (_, decision @ Self::Perform(_)) => decision,
            (Self::Swallow, _) | (_, Self::Swallow) => Self::Swallow,
            (Self::Pass, Self::Pass) => Self::Pass,
        }
    }
}
