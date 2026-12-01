//! Hide with Command-M: the tap handler, the front app it tracks and the macOS calls behind it.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, Weak};

use islandcast_core::keyboard_mouse::hide_command_m::{self as policy, Action, Target};
use islandcast_core::keyboard_mouse::{EventFlags, Feature, tap_policy};
use objc2::runtime::AnyObject;
use objc2_app_kit::{
    NSApplicationActivationPolicy, NSRunningApplication, NSWorkspace,
    NSWorkspaceDidActivateApplicationNotification,
};
use objc2_core_foundation::CFString;
use objc2_core_graphics::{
    CGEvent, CGEventField, CGEventType, CGWindowListCopyWindowInfo, CGWindowListOption,
    kCGNullWindowID, kCGWindowLayer, kCGWindowOwnerPID,
};
use objc2_foundation::{NSArray, NSDictionary, NSNumber, NSString};

use super::context::Context;
use super::system::{self, Observation, Observe};
use super::tap::{Handler, Id, MainQueue, Tap, Verdict};

/// The system side of Command-M, injected so a test can fake it.
pub(super) struct HideSystem {
    pub(super) own_pid: i32,
    pub(super) frontmost: Box<dyn Fn() -> Option<Target> + Send + Sync>,
    pub(super) command_character: Box<dyn Fn(u16) -> Option<String> + Send + Sync>,
    pub(super) has_windows: Box<dyn Fn(i32) -> bool + Send + Sync>,
    pub(super) hide: Box<dyn Fn(i32) -> bool + Send + Sync>,
    pub(super) replay: Box<dyn Fn(i32, u16) + Send + Sync>,
    pub(super) observe_front_app: Observe,
    pub(super) observe_input_source: Observe,
}

impl HideSystem {
    pub(super) fn live() -> Self {
        Self {
            own_pid: i32::try_from(std::process::id()).unwrap_or_default(),
            frontmost: Box::new(|| {
                let app = NSWorkspace::sharedWorkspace().frontmostApplication()?;
                Some(Target {
                    process_identifier: app.processIdentifier(),
                    bundle_identifier: app.bundleIdentifier().map(|bundle| bundle.to_string()),
                    can_hide: app.activationPolicy() == NSApplicationActivationPolicy::Regular,
                })
            }),
            command_character: Box::new(system::command_character),
            has_windows: Box::new(has_windows),
            hide: Box::new(|pid| {
                NSRunningApplication::runningApplicationWithProcessIdentifier(pid)
                    .is_some_and(|app| app.hide())
            }),
            replay: Box::new(system::post_command_key),
            observe_front_app: Box::new(|callback| {
                // SAFETY: AppKit exports this immutable notification name for the process
                // lifetime.
                let name = unsafe { NSWorkspaceDidActivateApplicationNotification };
                system::observe_workspace(name, callback)
            }),
            observe_input_source: Box::new(system::observe_input_source),
        }
    }
}

/// Whether the process owns a normal-layer window that is on screen and not a desktop element.
fn has_windows(pid: i32) -> bool {
    let options =
        CGWindowListOption::OptionOnScreenOnly | CGWindowListOption::ExcludeDesktopElements;
    let Some(windows) = CGWindowListCopyWindowInfo(options, kCGNullWindowID) else {
        return false;
    };
    let windows: &AnyObject = windows.as_ref();
    let Some(windows) = windows.downcast_ref::<NSArray>() else {
        return false;
    };
    // SAFETY: Core Graphics exports immutable names for these window attributes.
    let (owner, layer) = unsafe { (kCGWindowOwnerPID, kCGWindowLayer) };
    windows.iter().any(|window| {
        let Some(window) = window.downcast_ref::<NSDictionary>() else {
            return false;
        };
        let number = |name: &CFString| {
            let name: &NSString = name.as_ref();
            Some(
                window
                    .objectForKey(name)?
                    .downcast::<NSNumber>()
                    .ok()?
                    .intValue(),
            )
        };
        number(owner) == Some(pid) && number(layer) == Some(0)
    })
}

struct TapState {
    key_code: u16,
    target: Option<Target>,
}

impl Default for TapState {
    fn default() -> Self {
        Self {
            key_code: policy::FALLBACK_KEY_CODE,
            target: None,
        }
    }
}

struct Inner {
    system: HideSystem,
    state: Arc<Mutex<TapState>>,
    generation: AtomicU64,
    main: MainQueue,
}

impl Inner {
    fn relayout(&self) {
        let key_code = policy::key_code(&self.system.command_character);
        self.state().key_code = key_code;
    }

    fn refresh_target(&self) {
        let target = (self.system.frontmost)();
        self.state().target = target;
    }

    fn hide(&self, pid: i32, key_code: u16, generation: u64) {
        if generation != self.generation.load(Ordering::Acquire) {
            return;
        }
        let Some(app) = (self.system.frontmost)().filter(|app| app.process_identifier == pid)
        else {
            return;
        };
        let is_finder = app.bundle_identifier.as_deref() == Some(policy::FINDER_BUNDLE_IDENTIFIER);
        let has_windows = is_finder && (self.system.has_windows)(pid);
        if policy::should_hide(pid, self.system.own_pid, is_finder, has_windows)
            && (self.system.hide)(pid)
        {
            return;
        }
        (self.system.replay)(pid, key_code);
    }

    fn state(&self) -> std::sync::MutexGuard<'_, TapState> {
        self.state.lock().expect("hide state lock poisoned")
    }
}

pub(super) struct HideCommandM {
    inner: Arc<Inner>,
    context: Context,
    subscription: Option<Id>,
    observers: Vec<Observation>,
}

impl HideCommandM {
    pub(super) fn new(context: Context, system: HideSystem, main: MainQueue) -> Self {
        Self {
            inner: Arc::new(Inner {
                system,
                state: Arc::default(),
                generation: AtomicU64::new(0),
                main,
            }),
            context,
            subscription: None,
            observers: Vec::new(),
        }
    }

    pub(super) fn start(&mut self) {
        if self.subscription.is_some() {
            return;
        }
        let inner = &self.inner;
        inner.relayout();
        inner.refresh_target();
        let generation = inner.generation.load(Ordering::Acquire);
        let handler = {
            let (state, own_pid) = (inner.state.clone(), inner.system.own_pid);
            let (weak, main) = (Arc::downgrade(inner), inner.main.clone());
            move |_: CGEventType, event: &CGEvent| {
                let (key_code, target) = {
                    let state = state.lock().expect("hide state lock poisoned");
                    (state.key_code, state.target.clone())
                };
                let field = |field| CGEvent::integer_value_field(Some(event), field);
                let action = policy::action(
                    field(CGEventField::KeyboardEventKeycode),
                    EventFlags(CGEvent::flags(Some(event)).0),
                    field(CGEventField::KeyboardEventAutorepeat) != 0,
                    key_code,
                    target.as_ref(),
                    own_pid,
                );
                match action {
                    Action::Pass => Verdict::Pass,
                    Action::Swallow => Verdict::Swallow,
                    Action::Hide(pid) => {
                        let weak = weak.clone();
                        main(Box::new(move || {
                            if let Some(inner) = weak.upgrade() {
                                inner.hide(pid, key_code, generation);
                            }
                        }));
                        Verdict::Swallow
                    }
                }
            }
        };
        self.subscription = Some(self.context.subscribe(Tap {
            feature: Feature::HideCommandM,
            mask: tap_policy::mask(CGEventType::KeyDown.0),
            skips_synthetic: true,
            handler: Handler::Synchronous(Arc::new(handler)),
            reset: Some(on(inner, Inner::refresh_target)),
        }));
        self.observers = vec![
            (inner.system.observe_front_app)(on(inner, Inner::refresh_target)),
            (inner.system.observe_input_source)(on(inner, Inner::relayout)),
        ];
    }

    pub(super) fn stop(&mut self) {
        self.inner.generation.fetch_add(1, Ordering::AcqRel);
        if let Some(subscription) = self.subscription.take() {
            self.context.unsubscribe(subscription);
        }
        self.observers.clear();
        *self.inner.state() = TapState::default();
    }
}

fn on(inner: &Arc<Inner>, action: fn(&Inner)) -> Arc<dyn Fn() + Send + Sync> {
    let weak: Weak<Inner> = Arc::downgrade(inner);
    Arc::new(move || {
        if let Some(inner) = weak.upgrade() {
            action(&inner);
        }
    })
}
