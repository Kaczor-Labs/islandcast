// Ported player handling from Vorssaint Utils,
// Sources/Vorssaint/Services/Audio/MusicLaunchBlocker.swift, 89d2626, GPL-3.0-or-later.

use std::{ptr::NonNull, sync::Arc, time::Duration};

use block2::RcBlock;
use islandcast_core::display_sound::{LastPlayer, MusicApp, MusicApplications, MusicProcess};
use objc2::{rc::Retained, runtime::AnyObject};
use objc2_app_kit::{
    NSApplicationDidChangeScreenParametersNotification, NSRunningApplication, NSWorkspace,
    NSWorkspaceApplicationKey, NSWorkspaceDidLaunchApplicationNotification,
    NSWorkspaceDidTerminateApplicationNotification, NSWorkspaceScreensDidSleepNotification,
    NSWorkspaceScreensDidWakeNotification, NSWorkspaceWillLaunchApplicationNotification,
};
use objc2_core_graphics::{CGEventSource, CGEventSourceStateID, CGEventType};
use objc2_foundation::{
    NSDistributedNotificationCenter, NSNotification, NSNotificationCenter, NSNotificationName,
    NSOperationQueue, NSProcessInfo, NSString, ns_string,
};

use crate::main_thread;

/// A workspace or display notification with plain Rust data.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorkspaceEvent {
    DisplaysChanged,
    DisplaysSleeping,
    DisplaysWoke,
}

/// A workspace notification for either of the system music players.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MusicEvent {
    Launched {
        process: MusicProcess,
        at: Duration,
        last_gesture: Option<Duration>,
    },
    Exited(MusicProcess),
}

/// Monotonic uptime in the same time domain as a session event timestamp.
pub fn uptime() -> Duration {
    Duration::try_from_secs_f64(NSProcessInfo::processInfo().systemUptime()).unwrap_or_default()
}

fn last_gesture(at: Duration) -> Option<Duration> {
    [
        CGEventType::LeftMouseDown,
        CGEventType::LeftMouseUp,
        CGEventType::RightMouseDown,
        CGEventType::RightMouseUp,
        CGEventType::OtherMouseDown,
        CGEventType::OtherMouseUp,
        CGEventType::KeyDown,
    ]
    .into_iter()
    .filter_map(|kind| {
        Duration::try_from_secs_f64(CGEventSource::seconds_since_last_event_type(
            CGEventSourceStateID::CombinedSessionState,
            kind,
        ))
        .ok()
    })
    .min()
    .and_then(|age| at.checked_sub(age))
}

fn bundle_id(app: MusicApp) -> &'static NSString {
    match app {
        MusicApp::AppleMusic => ns_string!("com.apple.Music"),
        MusicApp::ITunes => ns_string!("com.apple.iTunes"),
    }
}

fn music_process(app: &NSRunningApplication) -> Option<MusicProcess> {
    let bundle = app.bundleIdentifier()?;
    let app_id = [MusicApp::AppleMusic, MusicApp::ITunes]
        .into_iter()
        .find(|&candidate| *bundle == *bundle_id(candidate))?;
    Some(MusicProcess {
        app: app_id,
        pid: app.processIdentifier(),
    })
}

/// Public AppKit access to the two system players.
#[derive(Debug, Default)]
pub struct WorkspaceMusic(Option<Retained<NSRunningApplication>>);

impl WorkspaceMusic {
    fn application(&self, process: MusicProcess) -> Option<Retained<NSRunningApplication>> {
        if let Some(app) = &self.0
            && music_process(app) == Some(process)
        {
            return Some(app.clone());
        }
        let app = NSRunningApplication::runningApplicationWithProcessIdentifier(process.pid)?;
        (music_process(&app) == Some(process)).then_some(app)
    }
}

impl MusicApplications for WorkspaceMusic {
    fn music_is_running(&self) -> bool {
        [MusicApp::AppleMusic, MusicApp::ITunes]
            .into_iter()
            .any(|app| {
                !NSRunningApplication::runningApplicationsWithBundleIdentifier(bundle_id(app))
                    .is_empty()
            })
    }

    fn force_quit(&self, process: MusicProcess) -> bool {
        main_thread();
        self.application(process)
            .is_some_and(|app| app.forceTerminate())
    }

    fn quit(&self, process: MusicProcess) -> bool {
        main_thread();
        self.application(process).is_some_and(|app| app.terminate())
    }
}

/// Watches display configuration and workspace events until dropped.
#[derive(Debug)]
pub struct WorkspaceEvents(Vec<(Retained<NSNotificationCenter>, Retained<AnyObject>)>);

impl WorkspaceEvents {
    /// Registers main-queue callbacks for display lifecycle events.
    pub fn watch_displays(callback: impl Fn(WorkspaceEvent) + Send + Sync + 'static) -> Self {
        main_thread();
        let callback = Arc::new(callback);
        let workspace = NSWorkspace::sharedWorkspace().notificationCenter();
        let application = NSNotificationCenter::defaultCenter();
        // SAFETY: These notification names are immutable constants supplied by AppKit.
        let simple = unsafe {
            [
                (
                    &application,
                    NSApplicationDidChangeScreenParametersNotification,
                    WorkspaceEvent::DisplaysChanged,
                ),
                (
                    &workspace,
                    NSWorkspaceScreensDidSleepNotification,
                    WorkspaceEvent::DisplaysSleeping,
                ),
                (
                    &workspace,
                    NSWorkspaceScreensDidWakeNotification,
                    WorkspaceEvent::DisplaysWoke,
                ),
            ]
        };
        let mut observers = Vec::new();
        for (center, name, event) in simple {
            let callback = callback.clone();
            observers.push(observe(center, name, move |_| callback(event)));
        }
        Self(observers)
    }

    /// Watches system player launches, exits and distributed playback announcements on the main queue.
    pub fn watch_music(
        callback: impl Fn(MusicEvent, &WorkspaceMusic) + Send + Sync + 'static,
        playback: impl Fn(LastPlayer) + Send + Sync + 'static,
    ) -> Self {
        main_thread();
        let callback = Arc::new(callback);
        let workspace = NSWorkspace::sharedWorkspace().notificationCenter();
        let mut observers = Vec::new();
        // SAFETY: These notification names are immutable constants supplied by AppKit.
        let music = unsafe {
            [
                (NSWorkspaceWillLaunchApplicationNotification, false),
                (NSWorkspaceDidLaunchApplicationNotification, false),
                (NSWorkspaceDidTerminateApplicationNotification, true),
            ]
        };
        for (name, exited) in music {
            let callback = callback.clone();
            observers.push(observe(&workspace, name, move |notification| {
                // SAFETY: NSWorkspaceApplicationKey is an immutable constant supplied by AppKit.
                let Some(app) = notification
                    .userInfo()
                    .and_then(|data| data.objectForKey(unsafe { NSWorkspaceApplicationKey }))
                    .and_then(|value| value.downcast::<NSRunningApplication>().ok())
                else {
                    return;
                };
                if let Some(process) = music_process(&app) {
                    let event = if exited {
                        MusicEvent::Exited(process)
                    } else {
                        let at = uptime();
                        MusicEvent::Launched {
                            process,
                            at,
                            last_gesture: last_gesture(at),
                        }
                    };
                    callback(event, &WorkspaceMusic(Some(app)));
                }
            }));
        }
        let distributed = NSDistributedNotificationCenter::defaultCenter().into_super();
        let playback = Arc::new(playback);
        for player in LastPlayer::ALL {
            let playback = playback.clone();
            let name = NSString::from_str(player.announcement());
            observers.push(observe(&distributed, &name, move |notification| {
                let state = notification
                    .userInfo()
                    .and_then(|data| data.objectForKey(ns_string!("Player State")))
                    .and_then(|value| value.downcast::<NSString>().ok())
                    .map(|state| state.to_string());
                if let Some(player) = LastPlayer::playing(player.announcement(), state.as_deref()) {
                    playback(player);
                }
            }));
        }
        Self(observers)
    }
}

fn observe(
    center: &Retained<NSNotificationCenter>,
    name: &NSNotificationName,
    callback: impl Fn(&NSNotification) + Send + Sync + 'static,
) -> (Retained<NSNotificationCenter>, Retained<AnyObject>) {
    let block = RcBlock::new(move |note: NonNull<NSNotification>| {
        // SAFETY: The notification center lends a live notification for this callback.
        callback(unsafe { note.as_ref() });
    });
    // SAFETY: The center copies the block, whose captured state is Send and Sync.
    let token = unsafe {
        center.addObserverForName_object_queue_usingBlock(
            Some(name),
            None,
            Some(&NSOperationQueue::mainQueue()),
            &block,
        )
    };
    (center.clone(), token.into())
}

impl Drop for WorkspaceEvents {
    fn drop(&mut self) {
        for (center, token) in &self.0 {
            // SAFETY: Every observer is removed from the same center that created it.
            unsafe { center.removeObserver(token) };
        }
    }
}
