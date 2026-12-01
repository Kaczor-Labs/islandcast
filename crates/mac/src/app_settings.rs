// Ported from Tinycast (https://github.com/abue-ammar/tinycast), commit
// ea30b309809b1337a7716c4239a28a119d831fc5,
// Tinycast/Platform/LaunchAtLogin.swift and
// Tinycast/Features/Calculator/Service/RegionNumberFormatMonitor.swift. AGPL-3.0-or-later.

use std::ptr::NonNull;

use block2::RcBlock;
use islandcast_core::launcher::calc::number_format::NumberFormat;
use objc2::msg_send;
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject};
use objc2_foundation::{
    NSBundle, NSCurrentLocaleDidChangeNotification, NSError, NSLocale, NSNotification,
    NSNotificationCenter, NSNumberFormatter, NSNumberFormatterStyle, ns_string,
};

#[link(name = "ServiceManagement", kind = "framework")]
unsafe extern "C" {}

fn login_service() -> Option<Retained<AnyObject>> {
    // The executable alone is not a login item. ServiceManagement needs a main app bundle.
    let bundle = NSBundle::mainBundle();
    if bundle.bundleIdentifier().is_none()
        || bundle.bundleURL().pathExtension().as_deref() != Some(ns_string!("app"))
    {
        return None;
    }
    let class = AnyClass::get(c"SMAppService")?;
    // SAFETY: SMAppService.mainAppService is a factory method that returns an Objective-C object.
    unsafe { msg_send![class, mainAppService] }
}

fn login_enabled(service: &AnyObject) -> bool {
    // SAFETY: SMAppService.status returns SMAppServiceStatus, an NSInteger. Enabled is 1.
    let status: isize = unsafe { msg_send![service, status] };
    status == 1
}

/// Whether the main app bundle is registered and approved by macOS.
pub fn launch_at_login() -> bool {
    login_service().is_some_and(|service| login_enabled(&service))
}

/// Registers or unregisters the bundle through macOS, as requested by the user.
pub fn set_launch_at_login(enabled: bool) -> Result<(), String> {
    let service =
        login_service().ok_or("Launch Islandcast from its app bundle to change this setting.")?;
    if login_enabled(&service) == enabled {
        return Ok(());
    }
    // SAFETY: Both SMAppService methods return a BOOL and use an NSError out parameter.
    let result: Result<(), Retained<NSError>> = unsafe {
        if enabled {
            msg_send![&*service, registerAndReturnError: _]
        } else {
            msg_send![&*service, unregisterAndReturnError: _]
        }
    };
    result.map_err(|error| error.localizedDescription().to_string())
}

/// The current Language & Region separators and group widths.
pub fn number_format() -> NumberFormat {
    let locale = NSLocale::autoupdatingCurrentLocale();
    let formatter = NSNumberFormatter::new();
    formatter.setLocale(Some(&locale));
    formatter.setNumberStyle(NSNumberFormatterStyle::DecimalStyle);
    NumberFormat::from_region(
        &locale.decimalSeparator().to_string(),
        &locale.groupingSeparator().to_string(),
        formatter.groupingSize(),
        formatter.secondaryGroupingSize(),
    )
}

/// Calls back on the main queue when Language & Region changes.
pub fn on_number_format_changed(callback: impl Fn() + 'static) {
    crate::main_thread();
    let block = RcBlock::new(move |_: NonNull<NSNotification>| callback());
    // SAFETY: the observer delivers on the main queue, where this block and callback were made.
    unsafe {
        NSNotificationCenter::defaultCenter().addObserverForName_object_queue_usingBlock(
            Some(NSCurrentLocaleDidChangeNotification),
            None,
            Some(&objc2_foundation::NSOperationQueue::mainQueue()),
            &block,
        );
    }
}
