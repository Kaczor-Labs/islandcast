//! Reports the trackpad's Three Finger Drag setting at once and whenever System Settings
//! changes it.

use std::ffi::c_void;
use std::ptr;
use std::sync::Arc;

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{AnyThread, DefinedClass, define_class, msg_send};
use objc2_foundation::{
    NSDictionary, NSKeyValueChangeKey, NSKeyValueObservingOptions, NSObject,
    NSObjectNSKeyValueObserverRegistration, NSObjectProtocol, NSString, NSUserDefaults, ns_string,
};

/// The key the trackpad domains keep the setting under.
const KEY: &str = "TrackpadThreeFingerDrag";

struct Ivars {
    changed: Box<dyn Fn() + Send + Sync>,
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements, and the class implements no `Drop`.
    #[unsafe(super(NSObject))]
    #[ivars = Ivars]
    struct Observer;

    impl Observer {
        #[unsafe(method(observeValueForKeyPath:ofObject:change:context:))]
        fn observe_value(
            &self,
            _key_path: Option<&NSString>,
            _object: Option<&AnyObject>,
            _change: Option<&NSDictionary<NSKeyValueChangeKey, AnyObject>>,
            _context: *mut c_void,
        ) {
            (self.ivars().changed)();
        }
    }

    unsafe impl NSObjectProtocol for Observer {}
);

fn suite(domain: &str) -> Option<Retained<NSUserDefaults>> {
    NSUserDefaults::initWithSuiteName(NSUserDefaults::alloc(), Some(&NSString::from_str(domain)))
}

/// Whether any of the domains has the setting on, read afresh.
fn drag_enabled(domains: &[String]) -> bool {
    domains
        .iter()
        .any(|domain| suite(domain).is_some_and(|suite| suite.boolForKey(ns_string!(KEY))))
}

pub(super) struct DragMonitor {
    // An observation stops silently once its defaults object is freed, so the suites live as
    // long.
    suites: Vec<Retained<NSUserDefaults>>,
    observer: Retained<Observer>,
}

impl DragMonitor {
    /// Calls `changed` once per domain before returning, then on every change of the setting.
    pub(super) fn new(domains: &[&str], changed: Arc<dyn Fn(bool) + Send + Sync>) -> Self {
        let domains: Vec<String> = domains.iter().map(|domain| (*domain).to_owned()).collect();
        let suites: Vec<_> = domains.iter().filter_map(|domain| suite(domain)).collect();
        let observer = Observer::alloc().set_ivars(Ivars {
            changed: Box::new(move || changed(drag_enabled(&domains))),
        });
        // SAFETY: NSObject's `init` takes no arguments and initializes the superclass part.
        let observer: Retained<Observer> = unsafe { msg_send![super(observer), init] };
        for suite in &suites {
            // SAFETY: the observer implements the observation method and is removed in `drop`
            // before either object goes away; no context pointer is used.
            unsafe {
                suite.addObserver_forKeyPath_options_context(
                    &observer,
                    ns_string!(KEY),
                    NSKeyValueObservingOptions::Initial,
                    ptr::null_mut(),
                );
            }
        }
        Self { suites, observer }
    }
}

impl Drop for DragMonitor {
    fn drop(&mut self) {
        for suite in &self.suites {
            // SAFETY: the observer was added to this suite for this key path in `new`.
            unsafe { suite.removeObserver_forKeyPath(&self.observer, ns_string!(KEY)) };
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicU64, Ordering};

    use super::*;

    /// A defaults domain nothing else uses, so the setting reads as off.
    fn unused_domain() -> String {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        format!(
            "islandcast-drag-monitor-test.{}.{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        )
    }

    #[test]
    fn the_setting_is_read_at_once() {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let domain = unused_domain();
        let monitor = DragMonitor::new(&[domain.as_str()], {
            let seen = seen.clone();
            Arc::new(move |enabled| seen.lock().unwrap().push(enabled))
        });
        assert_eq!(
            *seen.lock().unwrap(),
            [false],
            "the setting is read at once"
        );
        drop(monitor);
        assert_eq!(
            *seen.lock().unwrap(),
            [false],
            "a dropped monitor reports nothing"
        );
    }

    /// Announces a change of the setting the way Foundation does, without writing a preference.
    fn announce_change(suite: &NSUserDefaults) {
        // SAFETY: both selectors take the key as their only argument and return nothing.
        unsafe {
            let _: () = msg_send![suite, willChangeValueForKey: ns_string!(KEY)];
            let _: () = msg_send![suite, didChangeValueForKey: ns_string!(KEY)];
        }
    }

    #[test]
    fn every_change_is_heard_until_the_monitor_is_dropped() {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let domain = unused_domain();
        let monitor = DragMonitor::new(&[domain.as_str()], {
            let seen = seen.clone();
            Arc::new(move |enabled| seen.lock().unwrap().push(enabled))
        });
        let observed = monitor.suites[0].clone();
        announce_change(&observed);
        assert_eq!(*seen.lock().unwrap(), [false, false], "a change arrives");
        announce_change(&observed);
        assert_eq!(
            *seen.lock().unwrap(),
            [false, false, false],
            "and so does the next one"
        );
        drop(monitor);
        announce_change(&observed);
        assert_eq!(
            *seen.lock().unwrap(),
            [false, false, false],
            "a dropped monitor reports nothing"
        );
    }

    #[test]
    fn each_domain_reports_when_it_is_first_observed() {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let (first, second) = (unused_domain(), unused_domain());
        let _monitor = DragMonitor::new(&[first.as_str(), second.as_str()], {
            let seen = seen.clone();
            Arc::new(move |enabled| seen.lock().unwrap().push(enabled))
        });
        assert_eq!(*seen.lock().unwrap(), [false, false]);
    }
}
