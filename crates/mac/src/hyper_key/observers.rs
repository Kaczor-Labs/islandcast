// Ported from Tinycast ea30b309809b1337a7716c4239a28a119d831fc5 (AGPL-3.0-or-later):
// Tinycast/Features/HotKeys/Service/HyperKeyManager.swift (system observation).

use std::ffi::c_void;
use std::ptr::{self, NonNull};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use block2::RcBlock;
use dispatch2::{DispatchQueue, DispatchTime};
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{AnyThread, Message, define_class, msg_send};
use objc2_app_kit::{
    NSApplicationWillTerminateNotification, NSWorkspace,
    NSWorkspaceDidActivateApplicationNotification, NSWorkspaceDidWakeNotification,
    NSWorkspaceSessionDidBecomeActiveNotification, NSWorkspaceSessionDidResignActiveNotification,
    NSWorkspaceWillSleepNotification,
};
use objc2_core_foundation::{
    CFDictionary, CFNotificationCenter, CFNotificationSuspensionBehavior, CFRetained, CFString,
};
use objc2_foundation::{
    NSDistributedNotificationCenter, NSKeyValueChangeKey, NSKeyValueObservingOptions,
    NSNotification, NSNotificationCenter, NSObject, NSObjectNSKeyValueObserverRegistration,
    NSObjectProtocol, NSString, ns_string,
};

use super::{Pause, SystemEvent, system_event};

pub(super) struct Observers {
    _local: Vec<Observation>,
    _darwin: Option<Darwin>,
    _blockers: BlockingApps,
}

impl Observers {
    pub(super) fn start() -> Self {
        let workspace = NSWorkspace::sharedWorkspace().notificationCenter();
        let distributed = NSDistributedNotificationCenter::defaultCenter();
        // SAFETY: AppKit exports these immutable notification names for the life of the process.
        let local = unsafe {
            [
                (
                    workspace.as_ref(),
                    NSWorkspaceDidActivateApplicationNotification,
                    SystemEvent::AppActivated,
                ),
                (
                    workspace.as_ref(),
                    NSWorkspaceWillSleepNotification,
                    SystemEvent::Pause(Pause::Sleep, true),
                ),
                (
                    workspace.as_ref(),
                    NSWorkspaceDidWakeNotification,
                    SystemEvent::Pause(Pause::Sleep, false),
                ),
                (
                    workspace.as_ref(),
                    NSWorkspaceSessionDidResignActiveNotification,
                    SystemEvent::Pause(Pause::Session, true),
                ),
                (
                    workspace.as_ref(),
                    NSWorkspaceSessionDidBecomeActiveNotification,
                    SystemEvent::Pause(Pause::Session, false),
                ),
                (
                    distributed.as_ref(),
                    ns_string!("com.apple.screenIsLocked"),
                    SystemEvent::Pause(Pause::Lock, true),
                ),
                (
                    distributed.as_ref(),
                    ns_string!("com.apple.screenIsUnlocked"),
                    SystemEvent::Pause(Pause::Lock, false),
                ),
                (
                    NSNotificationCenter::defaultCenter().as_ref(),
                    NSApplicationWillTerminateNotification,
                    SystemEvent::Quit,
                ),
            ]
            .into_iter()
            .map(|(center, name, event)| Observation::new(center, name, event))
            .collect()
        };
        Self {
            _local: local,
            _darwin: Darwin::start(),
            _blockers: BlockingApps::start(),
        }
    }
}

struct Observation {
    center: Retained<NSNotificationCenter>,
    token: Retained<AnyObject>,
}

impl Observation {
    fn new(center: &NSNotificationCenter, name: &NSString, event: SystemEvent) -> Self {
        let block = RcBlock::new(move |_: NonNull<NSNotification>| {
            if objc2::MainThreadMarker::new().is_some() {
                system_event(event);
            } else {
                DispatchQueue::main().exec_async(move || system_event(event));
            }
        });
        // SAFETY: the block needs no borrowed inputs and is removed with its owned token.
        let token = unsafe {
            center.addObserverForName_object_queue_usingBlock(Some(name), None, None, &block)
        };
        Self {
            center: center.retain(),
            token: token.into(),
        }
    }
}

impl Drop for Observation {
    fn drop(&mut self) {
        // SAFETY: the token belongs to this notification center.
        unsafe { self.center.removeObserver(&self.token) };
    }
}

struct Darwin {
    center: CFRetained<CFNotificationCenter>,
    names: [CFRetained<CFString>; 2],
}

impl Darwin {
    fn start() -> Option<Self> {
        let center = CFNotificationCenter::darwin_notify_center()?;
        let names = [
            "com.apple.coregraphics.eventTapRemoved",
            "com.apple.tcc.access.changed",
        ]
        .map(CFString::from_str);
        for (name, callback) in names.iter().zip([
            removed as unsafe extern "C-unwind" fn(_, _, _, _, _),
            permission,
        ]) {
            // SAFETY: the Darwin center ignores object, and the static token outlives each observer.
            unsafe {
                center.add_observer(
                    token(),
                    Some(callback),
                    Some(name),
                    ptr::null(),
                    CFNotificationSuspensionBehavior::DeliverImmediately,
                );
            }
        }
        Some(Self { center, names })
    }
}

static OBSERVER_TOKEN: u8 = 0;

fn token() -> *const c_void {
    ptr::from_ref(&OBSERVER_TOKEN).cast()
}

impl Drop for Darwin {
    fn drop(&mut self) {
        for name in &self.names {
            // SAFETY: this is the same center, token, name and object as the registration.
            unsafe {
                self.center
                    .remove_observer(token(), Some(name), ptr::null())
            };
        }
    }
}

unsafe extern "C-unwind" fn removed(
    _: *mut CFNotificationCenter,
    _: *mut c_void,
    _: *const CFString,
    _: *const c_void,
    _: *const CFDictionary,
) {
    DispatchQueue::main().exec_async(|| system_event(SystemEvent::TapRemoved));
}

unsafe extern "C-unwind" fn permission(
    _: *mut CFNotificationCenter,
    _: *mut c_void,
    _: *const CFString,
    _: *const c_void,
    _: *const CFDictionary,
) {
    static PERMISSION_REFRESH_PENDING: AtomicBool = AtomicBool::new(false);
    if PERMISSION_REFRESH_PENDING.swap(true, Ordering::AcqRel) {
        return;
    }
    let time = DispatchTime::try_from(Duration::from_secs(1))
        .expect("one second is a valid dispatch interval");
    if DispatchQueue::main()
        .after(time, || {
            PERMISSION_REFRESH_PENDING.store(false, Ordering::Release);
            system_event(SystemEvent::PermissionChanged);
        })
        .is_err()
    {
        PERMISSION_REFRESH_PENDING.store(false, Ordering::Release);
    }
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements and the callback has no object state.
    #[unsafe(super(NSObject))]
    struct WorkspaceObserver;

    impl WorkspaceObserver {
        #[unsafe(method(observeValueForKeyPath:ofObject:change:context:))]
        fn observe_value(
            &self,
            _: Option<&NSString>,
            _: Option<&AnyObject>,
            _: Option<&objc2_foundation::NSDictionary<NSKeyValueChangeKey, AnyObject>>,
            _: *mut c_void,
        ) {
            DispatchQueue::main().exec_async(|| system_event(SystemEvent::RunningAppsChanged));
        }
    }

    unsafe impl NSObjectProtocol for WorkspaceObserver {}
);

struct BlockingApps {
    workspace: Retained<NSWorkspace>,
    observer: Retained<WorkspaceObserver>,
}

impl BlockingApps {
    fn start() -> Self {
        let workspace = NSWorkspace::sharedWorkspace();
        // SAFETY: NSObject's default init initializes this stateless observer.
        let observer: Retained<WorkspaceObserver> =
            unsafe { msg_send![WorkspaceObserver::alloc(), init] };
        // SAFETY: the observer implements KVO and is removed before either object is released.
        unsafe {
            workspace.addObserver_forKeyPath_options_context(
                &observer,
                ns_string!("runningApplications"),
                NSKeyValueObservingOptions::empty(),
                ptr::null_mut(),
            );
        }
        Self {
            workspace,
            observer,
        }
    }
}

impl Drop for BlockingApps {
    fn drop(&mut self) {
        // SAFETY: this removes the registration made exactly once in start.
        unsafe {
            self.workspace
                .removeObserver_forKeyPath(&self.observer, ns_string!("runningApplications"))
        };
    }
}
