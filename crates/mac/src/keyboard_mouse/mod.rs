//! macOS event delivery and system actions for Keyboard & Mouse.

mod system;
mod tap;

use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::fmt;
use std::ptr::{self, NonNull};
use std::rc::{Rc, Weak};

use block2::RcBlock;
use islandcast_core::keyboard_mouse::{App, Feature, Settings, Switch};
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{MainThreadMarker, Message};
use objc2_app_kit::{
    NSApplicationDidBecomeActiveNotification, NSWindowDidBecomeKeyNotification, NSWorkspace,
    NSWorkspaceDidActivateApplicationNotification, NSWorkspaceDidTerminateApplicationNotification,
    NSWorkspaceDidWakeNotification,
};
use objc2_core_foundation::{
    CFDictionary, CFNotificationCenter, CFNotificationSuspensionBehavior, CFRetained, CFString,
};
use objc2_foundation::{NSNotification, NSNotificationCenter, NSOperationQueue, NSString};

use tap::{Revisions, Worker};

thread_local! {
    static ACTIVE: RefCell<Weak<Control>> = const { RefCell::new(Weak::new()) };
}

/// Failure to start the keyboard event worker.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum StartError {
    /// `AppKit` observations must be registered on the main thread.
    #[error("keyboard and mouse must start on the main thread")]
    MainThread,
    /// This process already owns a keyboard and mouse runtime.
    #[error("keyboard and mouse is already running")]
    AlreadyRunning,
    /// The OS could not spawn the event worker thread.
    #[error("could not start keyboard and mouse worker: {0}")]
    Thread(#[source] std::io::Error),
    /// The event worker could not initialize its Core Foundation run loop.
    #[error("could not start keyboard and mouse run loop")]
    RunLoop,
}

/// The current state of the shared event tap.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u8)]
pub enum TapStatus {
    /// No eligible subscription is active, or the worker is processing a settings change.
    #[default]
    Inactive = 0,
    /// The worker installed the event tap.
    Active = 1,
    /// Installation or re-enabling failed and input is passing through normally.
    Failed = 2,
}

/// The desired settings and current availability for the settings page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Status {
    settings: Settings,
    trusted: bool,
    desktop: Switch,
    tap: TapStatus,
}

impl Status {
    /// Reports whether the OS has granted Accessibility to this process.
    #[must_use]
    pub fn accessibility_trusted(self) -> bool {
        self.trusted
    }

    /// Returns whether an enabled row needs an Accessibility grant.
    #[must_use]
    pub fn needs_accessibility(self, feature: Feature) -> bool {
        self.settings.switch(feature) == Switch::On && !self.trusted
    }

    /// Reports whether macOS can supply the feature's required system integration.
    #[must_use]
    pub fn supported(self, feature: Feature) -> bool {
        match feature {
            Feature::TrackpadMiddleClick => false,
            Feature::ShowDesktop => self.desktop == Switch::On,
            Feature::HideCommandM | Feature::QuitProtection => true,
        }
    }

    /// Returns the worker's most recent tap state.
    #[must_use]
    pub fn tap(self) -> TapStatus {
        self.tap
    }
}

/// Owns the system-session event tap and its event-driven settings observers.
pub struct Runtime {
    _observers: Observers,
    control: Rc<Control>,
}

impl fmt::Debug for Runtime {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Runtime")
            .field("status", &self.status())
            .finish_non_exhaustive()
    }
}

impl Runtime {
    /// Starts keyboard handling on the main thread, with tap delivery on a dedicated run loop.
    ///
    /// # Errors
    /// Returns an error off the main thread, if already running, or if the worker cannot start.
    pub fn start(settings: Settings) -> Result<Self, StartError> {
        MainThreadMarker::new().ok_or(StartError::MainThread)?;
        if ACTIVE.with(|active| active.borrow().strong_count() != 0) {
            return Err(StartError::AlreadyRunning);
        }
        let desktop = system::desktop_available();
        let control = Rc::new(Control {
            worker: Worker::start(desktop)?,
            settings: Cell::new(settings),
            revisions: Cell::default(),
            trusted: Cell::new(false),
            desktop,
            front: RefCell::new(None),
        });
        ACTIVE.with(|active| active.replace(Rc::downgrade(&control)));
        let observers = Observers::new();
        control.layout_changed();
        control.function_keys_changed();
        control.refresh();
        Ok(Self {
            _observers: observers,
            control,
        })
    }

    /// Applies a newly saved settings snapshot without restarting the application.
    pub fn apply_settings(&self, settings: Settings) {
        let previous = self.control.settings.replace(settings);
        for feature in Feature::ALL {
            let changed = previous.switch(feature) != settings.switch(feature)
                || feature == Feature::QuitProtection
                    && (previous.quit_mode() != settings.quit_mode()
                        || previous.protects_quit() != settings.protects_quit());
            if changed {
                self.control.bump(feature);
            }
        }
        self.control.refresh();
    }

    /// Rechecks Accessibility and schedules a tap refresh, for example when Settings opens.
    pub fn refresh_permissions(&self) {
        self.control.refresh();
    }

    /// Returns the current Accessibility, platform support, and tap status for Settings.
    #[must_use]
    pub fn status(&self) -> Status {
        Status {
            settings: self.control.settings.get(),
            trusted: self.control.trusted.get(),
            desktop: self.control.desktop,
            tap: self.control.worker.status(),
        }
    }

    /// Opens macOS Privacy & Security at Accessibility without requesting any grant.
    pub fn open_accessibility_settings(&self) -> bool {
        system::open_accessibility_settings()
    }
}

struct Control {
    worker: Worker,
    settings: Cell<Settings>,
    revisions: Cell<Revisions>,
    trusted: Cell<bool>,
    desktop: Switch,
    front: RefCell<Option<App>>,
}

impl Control {
    fn refresh(&self) {
        self.front_changed();
        let trusted = system::accessibility_trusted();
        self.trusted.set(trusted);
        self.worker
            .configure(self.settings.get(), trusted, self.revisions.get());
    }

    fn bump(&self, feature: Feature) -> u64 {
        let mut revisions = self.revisions.get();
        let revision = &mut revisions[feature as usize];
        *revision = revision.wrapping_add(1);
        self.revisions.set(revisions);
        revisions[feature as usize]
    }

    fn front_changed(&self) {
        let front = system::front_app();
        if *self.front.borrow() != front {
            self.front.replace(front.clone());
            self.worker
                .front_app(front, self.bump(Feature::QuitProtection));
        }
    }

    fn layout_changed(&self) {
        self.worker.layout(
            system::keyboard_layout(),
            self.bump(Feature::QuitProtection),
        );
    }

    fn function_keys_changed(&self) {
        self.worker.function_keys(system::standard_function_keys());
    }

    fn wake(&self) {
        self.worker.reset();
        self.refresh();
    }
}

#[derive(Default)]
struct Observers {
    local: Vec<(Retained<NSNotificationCenter>, Retained<AnyObject>)>,
    distributed: Option<CFRetained<CFNotificationCenter>>,
}

impl Observers {
    fn new() -> Self {
        let mut observers = Self::default();
        let workspace = NSWorkspace::sharedWorkspace().notificationCenter();
        let local = NSNotificationCenter::defaultCenter();
        // SAFETY: AppKit exports these immutable notification names for the process lifetime.
        unsafe {
            observers.observe(
                &workspace,
                NSWorkspaceDidActivateApplicationNotification,
                Control::front_changed,
            );
            observers.observe(
                &workspace,
                NSWorkspaceDidTerminateApplicationNotification,
                Control::front_changed,
            );
            observers.observe(&workspace, NSWorkspaceDidWakeNotification, Control::wake);
            observers.observe(
                &local,
                NSApplicationDidBecomeActiveNotification,
                Control::refresh,
            );
            observers.observe(&local, NSWindowDidBecomeKeyNotification, Control::refresh);
        }
        if let Some(center) = CFNotificationCenter::distributed_center() {
            let function = CFString::from_str(system::FUNCTION_KEYS_CHANGED);
            for name in [system::input_source_changed(), &*function] {
                // SAFETY: the distributed centre uses the main run loop. The callback has
                // no borrowed context and the names are retained by the registration.
                unsafe {
                    center.add_observer(
                        observer_id(),
                        Some(system_changed),
                        Some(name),
                        ptr::null(),
                        CFNotificationSuspensionBehavior::DeliverImmediately,
                    );
                }
            }
            observers.distributed = Some(center);
        }
        observers
    }

    fn observe(&mut self, center: &NSNotificationCenter, name: &NSString, update: fn(&Control)) {
        let callback = RcBlock::new(move |_: NonNull<NSNotification>| with_active(update));
        // SAFETY: the block captures only a function pointer and runs on the main queue.
        let observer = unsafe {
            center.addObserverForName_object_queue_usingBlock(
                Some(name),
                None,
                Some(&NSOperationQueue::mainQueue()),
                &callback,
            )
        };
        self.local.push((center.retain(), observer.into()));
    }
}

impl Drop for Observers {
    fn drop(&mut self) {
        for (center, observer) in &self.local {
            // SAFETY: each token remains retained and is removed from its registering centre.
            unsafe { center.removeObserver(observer) };
        }
        if let Some(center) = &self.distributed {
            // SAFETY: the address is the identity used to register both distributed observers.
            unsafe { center.remove_every_observer(observer_id()) };
        }
    }
}

fn observer_id() -> *const c_void {
    static ID: u8 = 0;
    ptr::from_ref(&ID).cast()
}

fn refresh_front_app() {
    with_active(Control::front_changed);
}

fn with_active(action: impl FnOnce(&Control)) {
    if MainThreadMarker::new().is_some() {
        let control = ACTIVE.with(|active| active.borrow().upgrade());
        if let Some(control) = control {
            action(&control);
        }
    }
}

extern "C-unwind" fn system_changed(
    _: *mut CFNotificationCenter,
    _: *mut c_void,
    name: *const CFString,
    _: *const c_void,
    _: *const CFDictionary,
) {
    with_active(|control| {
        // SAFETY: the centre supplies a notification name valid for the duration of this call.
        if unsafe { name.as_ref() } == Some(system::input_source_changed()) {
            control.layout_changed();
        } else {
            control.function_keys_changed();
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runtime_entry_point_rejects_a_background_thread() {
        let rejected = std::thread::spawn(|| {
            matches!(
                Runtime::start(Settings::default()),
                Err(StartError::MainThread)
            )
        })
        .join()
        .expect("runtime main-thread check must not panic");
        assert!(rejected);
    }

    #[test]
    fn grant_warning_depends_on_trust_and_the_individual_switch() {
        let mut settings = Settings::default();
        settings.set_switch(Feature::HideCommandM, Switch::Off);
        let missing = Status {
            settings,
            trusted: false,
            tap: TapStatus::Inactive,
            desktop: Switch::On,
        };
        assert!(!missing.needs_accessibility(Feature::HideCommandM));
        assert!(missing.needs_accessibility(Feature::QuitProtection));
        assert!(missing.needs_accessibility(Feature::TrackpadMiddleClick));
        assert!(!missing.supported(Feature::TrackpadMiddleClick));
        let trusted = Status {
            trusted: true,
            tap: TapStatus::Failed,
            ..missing
        };
        assert!(!trusted.needs_accessibility(Feature::QuitProtection));
        assert!(trusted.supported(Feature::QuitProtection));
        assert_eq!(trusted.tap(), TapStatus::Failed);
    }
}
