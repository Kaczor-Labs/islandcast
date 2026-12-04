// Ported from Tinycast ea30b309809b1337a7716c4239a28a119d831fc5 (AGPL-3.0-or-later):
// Tinycast/Features/HotKeys/Model/{HyperKeyEngine,PhysicalHyperKeyPress}.swift.

use std::collections::VecDeque;

use super::{
    CAPS_LOCK_FLAG, CAPS_LOCK_KEY, COMMAND_FLAG, COMMAND_KEY, CONTROL_FLAG, FN_FLAG, Mapping,
    OPTION_FLAG, PhysicalKey, Preferences, Route, SHIFT_FLAG,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EventKind {
    Down,
    Up,
    FlagsChanged,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Event {
    pub kind: EventKind,
    pub key_code: u16,
    pub flags: u64,
    pub repeat: bool,
    pub seconds: f64,
    pub secure_input: bool,
    pub timestamp: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Decision {
    Pass,
    Suppress,
    Rewrite {
        flags: u64,
        transition_key: Option<u16>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Effect {
    UnusedPress(f64),
    UnmappedCapsLock,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Source {
    Keyboard,
    Quartz,
}

#[derive(Debug, Default)]
struct ForwardedReleases(VecDeque<(Source, u64, f64)>);

impl ForwardedReleases {
    fn confirm(&mut self, source: Source, timestamp: u64, duration: f64) -> Option<f64> {
        if timestamp == 0 {
            return None;
        }
        if let Some(index) = self.0.iter().position(|(_, stamp, _)| *stamp == timestamp) {
            let (other, _, physical) = self.0[index];
            if other == source {
                return None;
            }
            self.0.remove(index);
            return Some(if source == Source::Keyboard {
                duration
            } else {
                physical
            });
        }
        if self.0.len() == 32 {
            self.0.pop_front();
        }
        self.0.push_back((source, timestamp, duration));
        None
    }
}

#[derive(Debug, Default)]
pub struct Engine {
    route: Option<Route>,
    hyper_flags: u64,
    quick_press_enabled: bool,
    active: bool,
    down_at: Option<f64>,
    used: bool,
    forwarded: Option<ForwardedReleases>,
    generation: u64,
}

impl Engine {
    /// Returns whether an F18 hold needs an explicit release.
    pub fn configure(&mut self, prefs: Preferences, route: Option<Route>) -> bool {
        let mut flags = COMMAND_FLAG | CONTROL_FLAG | OPTION_FLAG | 0x29;
        if prefs.includes_shift {
            flags |= SHIFT_FLAG | 0x2;
        }
        let quick_press_enabled = prefs.quick_press != super::QuickPress::None;
        if self.route == route
            && self.hyper_flags == flags
            && self.quick_press_enabled == quick_press_enabled
        {
            return false;
        }
        let release = self.reset();
        self.route = route;
        self.hyper_flags = flags;
        self.quick_press_enabled = quick_press_enabled;
        release
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn set_forwarding(&mut self, enabled: bool) {
        if enabled != self.forwarded.is_some() {
            self.cancel_press();
            self.forwarded = enabled.then(ForwardedReleases::default);
        }
    }

    pub fn physical_release(&mut self, timestamp: u64, duration: f64) -> Option<f64> {
        self.forwarded
            .as_mut()?
            .confirm(Source::Keyboard, timestamp, duration)
    }

    pub fn reset(&mut self) -> bool {
        self.cancel_press();
        self.end_hold()
    }

    fn end_hold(&mut self) -> bool {
        self.down_at = None;
        self.used = false;
        std::mem::take(&mut self.active) && self.route.is_some_and(|route| route.modifier.is_none())
    }

    fn cancel_press(&mut self) {
        self.down_at = None;
        if let Some(forwarded) = &mut self.forwarded {
            forwarded.0.clear();
        }
        self.generation = self.generation.wrapping_add(1);
    }

    fn remove_source(&self, route: Route, flags: u64) -> u64 {
        if route.key == PhysicalKey::CapsLock {
            return flags & !(CAPS_LOCK_FLAG | route.modifier.map_or(0, |key| key.device));
        }
        let Some(key) = route.modifier else {
            return flags;
        };
        let flags = flags & !key.device;
        if self.hyper_flags & key.flag == 0 && flags & key.other == 0 {
            flags & !key.flag
        } else {
            flags
        }
    }

    pub fn handle(&mut self, event: Event) -> (Decision, Option<Effect>) {
        let Some(route) = self.route else {
            return (Decision::Pass, None);
        };
        if route.key == PhysicalKey::CapsLock
            && event.key_code == CAPS_LOCK_KEY
            && event.kind == EventKind::FlagsChanged
        {
            self.cancel_press();
            return (Decision::Pass, Some(Effect::UnmappedCapsLock));
        }
        if event.key_code != route.key_code {
            if !route.modifier_held(event.flags).unwrap_or(self.active) {
                if self.active {
                    self.reset();
                }
                return (Decision::Pass, None);
            }
            self.used |= event.kind != EventKind::Up;
            return (
                Decision::Rewrite {
                    flags: self.remove_source(route, event.flags) | self.hyper_flags,
                    transition_key: None,
                },
                None,
            );
        }
        let flags = self.remove_source(route, event.flags);
        if let Some(down) = route.modifier_held(event.flags) {
            return if event.kind == EventKind::FlagsChanged {
                self.transition(route, down, flags, event)
            } else {
                (Decision::Pass, None)
            };
        }
        if event.kind == EventKind::FlagsChanged {
            return (Decision::Pass, None);
        }
        if event.repeat {
            return (Decision::Suppress, None);
        }
        self.transition(
            route,
            event.kind == EventKind::Down,
            flags & !FN_FLAG,
            event,
        )
    }

    fn transition(
        &mut self,
        route: Route,
        down: bool,
        flags: u64,
        event: Event,
    ) -> (Decision, Option<Effect>) {
        let rewrite = |flags| Decision::Rewrite {
            flags,
            transition_key: Some(COMMAND_KEY),
        };
        if down {
            if !self.active {
                self.active = true;
                if self.quick_press_enabled && route.key == PhysicalKey::CapsLock {
                    self.down_at = Some(event.seconds);
                }
                self.used = event.secure_input;
            }
            return (rewrite(flags | self.hyper_flags), None);
        }
        if !self.active && route.modifier.is_none() {
            return (Decision::Suppress, None);
        }
        let effect = if !self.used {
            self.down_at.and_then(|start| {
                let duration = event.seconds - start;
                match &mut self.forwarded {
                    Some(releases) => releases.confirm(Source::Quartz, event.timestamp, duration),
                    None => Some(duration),
                }
                .map(Effect::UnusedPress)
            })
        } else {
            None
        };
        self.end_hold();
        (rewrite(flags), effect)
    }
}

#[derive(Debug)]
pub struct PhysicalPress {
    mapping: Mapping,
    hold: Option<Hold>,
}

#[derive(Debug)]
struct Hold {
    device: u32,
    usage: u64,
    unused_since: Option<f64>,
}

impl PhysicalPress {
    pub const FN_USAGES: [u64; 2] = [0x00ff_0000_0003, 0xff01_0000_0003];

    pub fn new(mapping: Mapping) -> Self {
        Self {
            mapping,
            hold: None,
        }
    }

    pub fn remove(&mut self, device: u32) {
        if self.hold.as_ref().is_some_and(|hold| hold.device == device) {
            self.cancel();
        }
    }

    pub fn cancel(&mut self) {
        self.hold = None;
    }

    pub fn handle(&mut self, device: u32, usage: u64, down: bool, seconds: f64) -> Option<f64> {
        if let Some(hold) = &mut self.hold {
            if hold.device == device && hold.usage == usage {
                if down {
                    return None;
                }
                return self.hold.take()?.unused_since.map(|start| seconds - start);
            }
            if down
                || (0x7_0000_00e0..=0x7_0000_00e7).contains(&usage)
                || Self::FN_USAGES.contains(&usage)
            {
                hold.unused_since = None;
            }
        } else if down && (usage == self.mapping.source || usage == self.mapping.destination) {
            self.hold = Some(Hold {
                device,
                usage,
                unused_since: Some(seconds),
            });
        }
        None
    }
}
