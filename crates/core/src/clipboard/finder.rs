mod image;
mod path;

pub use image::{
    ImageKeyRoute, ImageSaveError, ImageSaveToken, ImageSaves, MAX_FINDER_IMAGE_BYTES, save_png,
};
pub use path::{
    Browser, CopyPath, CopyPathError, CopyPathReader, CopyPathResult, CopyPathTarget,
    CopyPathToken, Window,
};

/// Focus within Finder, determined from the focused element and its ancestors.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FinderFocus {
    FileSelection,
    FileList,
    Text,
    Blocked,
}

/// A shortcut character translated using the active keyboard layout.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FinderKey {
    CommandX,
    CommandC,
    CommandV,
    Escape,
    Other,
}

/// One intercepted Finder key or rename request, awaiting a fresh focus read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FinderRequest {
    pub pid: i32,
    pub key_code: Option<u16>,
    kind: Requested,
    generation: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Requested {
    Cut,
    Paste,
    Rename,
}

/// Outcome of a Finder interception or its subsequent system operation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FinderRoute {
    Pass,
    Swallow,
    Check(FinderRequest),
    Copy,
    Move,
    Rename,
    Replay,
    Forward,
    Drop,
}

/// Tracks only Finder's pending cut version and temporarily swallowed keys.
#[derive(Debug, Default)]
pub struct FinderKeys {
    cut_version: Option<i64>,
    generation: u64,
    cuts_in_flight: usize,
    swallowed: std::collections::BTreeSet<u16>,
    waiting_for_activation: bool,
}

impl FinderKeys {
    /// Routes an original key-down without waiting on Accessibility.
    pub fn down(&mut self, key: FinderKeyEvent, finder_pid: Option<i32>) -> FinderRoute {
        if key.generated {
            return FinderRoute::Pass;
        }
        if self.swallowed.contains(&key.code) {
            return FinderRoute::Swallow;
        }
        if matches!(key.key, FinderKey::Escape | FinderKey::CommandC) {
            self.forget();
            return FinderRoute::Pass;
        }
        let Some(pid) = finder_pid.filter(|_| !key.repeat) else {
            return FinderRoute::Pass;
        };
        let kind = match key.key {
            FinderKey::CommandX => {
                self.cuts_in_flight += 1;
                Requested::Cut
            }
            FinderKey::CommandV if self.cut_version.is_some() || self.cuts_in_flight > 0 => {
                Requested::Paste
            }
            _ => return FinderRoute::Pass,
        };
        self.swallowed.insert(key.code);
        FinderRoute::Check(FinderRequest {
            pid,
            key_code: Some(key.code),
            kind,
            generation: self.generation,
        })
    }

    /// Consumes the matching key-up of an intercepted key.
    pub fn up(&mut self, code: u16) -> FinderRoute {
        if self.swallowed.remove(&code) {
            FinderRoute::Swallow
        } else {
            FinderRoute::Pass
        }
    }

    /// Drops the pending cut when the clipboard is replaced or the switch turns off.
    pub fn forget(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.cut_version = None;
    }

    /// Discards pending keys and rename when the interceptor has been removed.
    pub fn reset(&mut self) {
        self.forget();
        self.cuts_in_flight = 0;
        self.swallowed.clear();
        self.waiting_for_activation = false;
    }

    /// Starts quick rename now, or waits for the next activation when the launcher is frontmost.
    pub fn rename(&mut self, front: RenameFront) -> FinderRoute {
        self.waiting_for_activation = front == RenameFront::Launcher;
        match front {
            RenameFront::Finder(pid) => FinderRoute::Check(FinderRequest {
                pid,
                key_code: None,
                kind: Requested::Rename,
                generation: self.generation,
            }),
            _ => FinderRoute::Drop,
        }
    }

    /// Completes a rename that was waiting for the launcher to hand back focus.
    pub fn activated(&mut self, front: RenameFront) -> FinderRoute {
        if !std::mem::take(&mut self.waiting_for_activation) {
            return FinderRoute::Drop;
        }
        match front {
            RenameFront::Finder(_) => self.rename(front),
            _ => FinderRoute::Drop,
        }
    }

    /// Resolves an intercepted request using its own current Finder focus and clipboard version.
    pub fn resolve(
        &mut self,
        request: FinderRequest,
        focus: Option<FinderFocus>,
        version: i64,
    ) -> FinderRoute {
        if request.kind == Requested::Cut {
            self.cuts_in_flight = self.cuts_in_flight.saturating_sub(1);
        }
        let Some(focus) = focus else {
            return if request.key_code.is_some() {
                FinderRoute::Forward
            } else {
                FinderRoute::Drop
            };
        };
        let replay = if request.key_code.is_some() {
            FinderRoute::Replay
        } else {
            FinderRoute::Drop
        };
        match focus {
            FinderFocus::Text => replay,
            FinderFocus::Blocked => {
                if request.kind != Requested::Rename {
                    self.forget();
                }
                replay
            }
            FinderFocus::FileList | FinderFocus::FileSelection => match request.kind {
                Requested::Cut if focus == FinderFocus::FileSelection => {
                    if request.generation == self.generation {
                        self.cut_version = version.checked_add(1);
                    }
                    FinderRoute::Copy
                }
                Requested::Cut => replay,
                Requested::Paste => {
                    let is_cut =
                        request.generation == self.generation && self.cut_version == Some(version);
                    self.forget();
                    if is_cut { FinderRoute::Move } else { replay }
                }
                Requested::Rename => FinderRoute::Rename,
            },
        }
    }
}

/// A key event stripped of platform-specific handles.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FinderKeyEvent {
    pub key: FinderKey,
    pub code: u16,
    pub repeat: bool,
    pub generated: bool,
}

/// Foreground application relative to a Rename in Finder invocation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RenameFront {
    Launcher,
    Finder(i32),
    Other,
}
