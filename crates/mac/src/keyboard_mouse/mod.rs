//! macOS event delivery and system actions for Keyboard & Mouse.

mod context;
mod drag_monitor;
mod hide_command_m;
mod hub;
mod middle_click;
mod quit_protection;
mod router;
mod show_desktop;
mod system;
mod tap;
mod tap_thread;
#[cfg(test)]
mod tests;
mod touch_source;

use std::cell::{Cell, RefCell};
use std::fmt;
use std::sync::atomic::{AtomicBool, Ordering};

use islandcast_core::keyboard_mouse::quit_protection::Configuration;
use islandcast_core::keyboard_mouse::{Feature, Settings, Switch};
use objc2::MainThreadMarker;
use objc2_app_kit::{NSApplicationDidBecomeActiveNotification, NSWindowDidBecomeKeyNotification};
use objc2_foundation::NSNotificationCenter;

use context::Context;
use hide_command_m::{HideCommandM, HideSystem};
use hub::Hub;
use middle_click::{MiddleClick, MiddleClickSystem};
use quit_protection::{QuitProtection, QuitSystem};
use show_desktop::{ShowDesktop, ShowDesktopSystem};
use system::Observation;
use tap::{EVENT_TAG, MainQueue};
use tap_thread::TapThread;

static RUNNING: AtomicBool = AtomicBool::new(false);

/// Failure to start Keyboard & Mouse.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum StartError {
    /// `AppKit` observations must be registered on the main thread.
    #[error("keyboard and mouse must start on the main thread")]
    MainThread,
    /// This process already owns a keyboard and mouse runtime.
    #[error("keyboard and mouse is already running")]
    AlreadyRunning,
}

/// The current state of the shared event tap.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TapStatus {
    /// No tap is needed, Accessibility is missing, or the worker is starting.
    #[default]
    Inactive,
    /// The event tap is installed and enabled.
    Active,
    /// Installation or re-enabling failed and input is passing through normally.
    Failed,
}

/// The desired settings and current availability for the settings page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Status {
    settings: Settings,
    trusted: bool,
    desktop: bool,
    trackpad: bool,
    tap: TapStatus,
}

impl Status {
    /// Reports whether the OS has granted Accessibility to this process, as last read.
    #[must_use]
    pub fn accessibility_trusted(self) -> bool {
        self.trusted
    }

    /// Returns whether an enabled row needs an Accessibility grant.
    #[must_use]
    pub fn needs_accessibility(self, feature: Feature) -> bool {
        self.settings.switch(feature) == Switch::On && !self.trusted
    }

    /// Reports whether this system has the entry points the feature calls.
    #[must_use]
    pub fn supported(self, feature: Feature) -> bool {
        match feature {
            Feature::TrackpadMiddleClick => self.trackpad,
            Feature::ShowDesktop => self.desktop,
            Feature::HideCommandM | Feature::QuitProtection => true,
        }
    }

    /// Returns the shared tap's state.
    #[must_use]
    pub fn tap(self) -> TapStatus {
        self.tap
    }
}

/// The four features, each running only while its switch is on.
struct Modules {
    contexts: [Context; Feature::ALL.len()],
    main: MainQueue,
    hide: Option<HideCommandM>,
    show_desktop: Option<ShowDesktop>,
    quit: Option<QuitProtection>,
    middle_click: Option<MiddleClick>,
}

impl Modules {
    fn context(&self, feature: Feature) -> Context {
        self.contexts[feature as usize].clone()
    }

    /// Starts the module of every switch that went on and stops the others, in settings order.
    fn apply(&mut self, settings: Settings) {
        let wanted = |feature| settings.switch(feature) == Switch::On;
        let configuration = Configuration {
            quit_enabled: settings.quit_enabled(),
            mode: settings.quit_mode(),
        };

        if !wanted(Feature::HideCommandM) {
            if let Some(mut module) = self.hide.take() {
                module.stop();
            }
        } else if self.hide.is_none() {
            let mut module = HideCommandM::new(
                self.context(Feature::HideCommandM),
                HideSystem::live(),
                self.main.clone(),
            );
            module.start();
            self.hide = Some(module);
        }

        if !wanted(Feature::ShowDesktop) {
            if let Some(mut module) = self.show_desktop.take() {
                module.stop();
            }
        } else if self.show_desktop.is_none() {
            let mut module = ShowDesktop::new(
                self.context(Feature::ShowDesktop),
                ShowDesktopSystem::live(),
                self.main.clone(),
            );
            module.start();
            self.show_desktop = Some(module);
        }

        if !wanted(Feature::QuitProtection) {
            if let Some(mut module) = self.quit.take() {
                module.stop();
            }
        } else if let Some(module) = &mut self.quit {
            module.set_configuration(configuration);
        } else {
            let mut module = QuitProtection::new(
                self.context(Feature::QuitProtection),
                QuitSystem::live(),
                configuration,
                self.main.clone(),
            );
            module.start();
            self.quit = Some(module);
        }

        if !wanted(Feature::TrackpadMiddleClick) {
            if let Some(mut module) = self.middle_click.take() {
                module.stop();
            }
        } else if self.middle_click.is_none() {
            let mut module = MiddleClick::new(
                self.context(Feature::TrackpadMiddleClick),
                MiddleClickSystem::live(),
            );
            module.start();
            self.middle_click = Some(module);
        }
    }
}

/// Owns the shared event tap and the modules of the four Keyboard & Mouse features.
pub struct Runtime {
    settings: Cell<Settings>,
    hub: Hub,
    modules: RefCell<Modules>,
    desktop: bool,
    trackpad: bool,
    _trust: [Observation; 2],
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
    /// Starts the features whose switches are on. Call it on the main thread.
    ///
    /// # Errors
    /// Returns an error off the main thread or while another runtime is alive.
    pub fn start(settings: Settings) -> Result<Self, StartError> {
        MainThreadMarker::new().ok_or(StartError::MainThread)?;
        if RUNNING.swap(true, Ordering::AcqRel) {
            return Err(StartError::AlreadyRunning);
        }
        let main = system::main_queue();
        let hub = Hub::new(
            EVENT_TAG,
            system::accessibility_trusted,
            TapThread::start,
            main.clone(),
        );
        // macOS announces no Accessibility grant, so trust is reread whenever the app or a
        // window comes forward.
        let trust = {
            // SAFETY: AppKit exports these immutable notification names for the process
            // lifetime.
            let names = unsafe {
                [
                    NSApplicationDidBecomeActiveNotification,
                    NSWindowDidBecomeKeyNotification,
                ]
            };
            names.map(|name| {
                let hub = hub.clone();
                system::observe(
                    &NSNotificationCenter::defaultCenter(),
                    name,
                    std::sync::Arc::new(move || hub.refresh_permission()),
                )
            })
        };
        let mut modules = Modules {
            contexts: Context::all(&hub),
            main,
            hide: None,
            show_desktop: None,
            quit: None,
            middle_click: None,
        };
        modules.apply(settings);
        Ok(Self {
            settings: Cell::new(settings),
            hub,
            modules: RefCell::new(modules),
            desktop: show_desktop::is_available(),
            trackpad: middle_click::is_available(),
            _trust: trust,
        })
    }

    /// Applies a newly saved settings snapshot without restarting the application.
    pub fn apply_settings(&self, settings: Settings) {
        self.settings.set(settings);
        self.modules.borrow_mut().apply(settings);
    }

    /// Rereads Accessibility and installs a tap that could not start, as when Settings opens.
    pub fn refresh_permissions(&self) {
        self.hub.refresh_permission();
    }

    /// Returns the current Accessibility, platform support, and tap status for Settings.
    #[must_use]
    pub fn status(&self) -> Status {
        let trusted = self.hub.is_trusted();
        let tap = if self.hub.is_running() {
            TapStatus::Active
        } else if trusted && self.hub.subscriber_count() > 0 && !self.hub.has_live_session() {
            TapStatus::Failed
        } else {
            TapStatus::Inactive
        };
        Status {
            settings: self.settings.get(),
            trusted,
            desktop: self.desktop,
            trackpad: self.trackpad,
            tap,
        }
    }

    /// Opens macOS Privacy & Security at Accessibility without requesting any grant.
    pub fn open_accessibility_settings(&self) -> bool {
        system::open_accessibility_settings()
    }
}

impl Drop for Runtime {
    fn drop(&mut self) {
        self.modules.borrow_mut().apply(Settings::all_off());
        self.hub.stop();
        RUNNING.store(false, Ordering::Release);
    }
}
