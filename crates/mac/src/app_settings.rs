// Ported from Tinycast (https://github.com/abue-ammar/tinycast), commit
// ea30b309809b1337a7716c4239a28a119d831fc5,
// Tinycast/Platform/LaunchAtLogin.swift, Tinycast/App/MenuBarItem.swift and
// Tinycast/Features/Calculator/Service/RegionNumberFormatMonitor.swift. AGPL-3.0-or-later.

use std::ptr::NonNull;

use block2::RcBlock;
use islandcast_core::launcher::calc::number_format::NumberFormat;
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject};
use objc2::{DefinedClass, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{
    NSApplication, NSImage, NSMenu, NSMenuItem, NSStatusBar, NSStatusItem,
    NSVariableStatusItemLength,
};
use objc2_foundation::{
    NSBundle, NSCurrentLocaleDidChangeNotification, NSError, NSLocale, NSNotification,
    NSNotificationCenter, NSNumberFormatter, NSNumberFormatterStyle, NSObject, NSObjectProtocol,
    NSString, ns_string,
};

use crate::main_thread;

#[link(name = "ServiceManagement", kind = "framework")]
unsafe extern "C" {}

fn login_service() -> Option<Retained<AnyObject>> {
    // The executable alone is not a login item. ServiceManagement needs a main app bundle.
    NSBundle::mainBundle().bundleIdentifier().filter(|_| {
        NSBundle::mainBundle()
            .bundleURL()
            .pathExtension()
            .as_deref()
            == Some(ns_string!("app"))
    })?;
    let class = AnyClass::get(c"SMAppService")?;
    // SAFETY: SMAppService.mainAppService is a factory method that returns an Objective-C object.
    unsafe { msg_send![class, mainAppService] }
}

/// Whether the main app bundle is registered and approved by macOS.
pub fn launch_at_login() -> bool {
    login_service().is_some_and(|service| {
        // SAFETY: status returns SMAppServiceStatus, an NSInteger. Enabled has raw value 1.
        let status: isize = unsafe { msg_send![&*service, status] };
        status == 1
    })
}

/// Registers or unregisters the bundle through macOS, as requested by the user.
pub fn set_launch_at_login(enabled: bool) -> Result<(), String> {
    let service =
        login_service().ok_or("Launch Islandcast from its app bundle to change this setting.")?;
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

struct MenuActions {
    open: Box<dyn Fn()>,
    settings: Box<dyn Fn()>,
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements and MenuTarget has no Drop.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = MenuActions]
    struct MenuTarget;

    impl MenuTarget {
        #[unsafe(method(openLauncher:))]
        fn open_launcher(&self, _: &AnyObject) {
            (self.ivars().open)();
        }

        #[unsafe(method(openSettings:))]
        fn open_settings(&self, _: &AnyObject) {
            (self.ivars().settings)();
        }
    }

    unsafe impl NSObjectProtocol for MenuTarget {}
);

/// Owns the system status item and its action target for as long as it is visible.
pub struct MenuBarItem {
    item: Retained<NSStatusItem>,
    _target: Retained<MenuTarget>,
}

impl MenuBarItem {
    pub fn new(open: impl Fn() + 'static, settings: impl Fn() + 'static) -> Self {
        let mtm = main_thread();
        let target = MenuTarget::alloc(mtm).set_ivars(MenuActions {
            open: Box::new(open),
            settings: Box::new(settings),
        });
        // SAFETY: NSObject's init initializes the superclass part.
        let target: Retained<MenuTarget> = unsafe { msg_send![super(target), init] };
        let item = NSStatusBar::systemStatusBar().statusItemWithLength(NSVariableStatusItemLength);
        if let Some(button) = item.button(mtm) {
            let icon = NSImage::imageWithSystemSymbolName_accessibilityDescription(
                ns_string!("bolt.fill"),
                Some(ns_string!("Islandcast")),
            );
            if let Some(icon) = &icon {
                icon.setTemplate(true);
            }
            button.setImage(icon.as_deref());
            button.setToolTip(Some(ns_string!("Islandcast")));
        }
        let menu = NSMenu::new(mtm);
        let app = NSApplication::sharedApplication(mtm);
        for (title, action, key, receiver) in [
            ("Open Islandcast", sel!(openLauncher:), "", target.as_ref()),
            ("Settings…", sel!(openSettings:), ",", target.as_ref()),
            ("Quit Islandcast", sel!(terminate:), "", app.as_ref()),
        ] {
            if action == sel!(terminate:) {
                menu.addItem(&NSMenuItem::separatorItem(mtm));
            }
            // SAFETY: Each selector is implemented by its receiver, both receivers outlive the menu.
            unsafe {
                let menu_item = NSMenuItem::initWithTitle_action_keyEquivalent(
                    NSMenuItem::alloc(mtm),
                    &NSString::from_str(title),
                    Some(action),
                    &NSString::from_str(key),
                );
                menu_item.setTarget(Some(receiver));
                menu.addItem(&menu_item);
            }
        }
        item.setMenu(Some(&menu));
        Self {
            item,
            _target: target,
        }
    }
}

impl Drop for MenuBarItem {
    fn drop(&mut self) {
        NSStatusBar::systemStatusBar().removeStatusItem(&self.item);
    }
}
