// Ported from Tinycast (https://github.com/abue-ammar/tinycast), commit
// ea30b309809b1337a7716c4239a28a119d831fc5,
// Tinycast/Platform/InputSourceSwitcher.swift. AGPL-3.0-or-later.

use std::ptr::NonNull;

use block2::RcBlock;
use objc2_core_foundation::{CFArray, CFBoolean, CFRetained, CFString, CFType};
use objc2_foundation::{
    NSDistributedNotificationCenter, NSNotification, NSOperationQueue, NSString,
};

#[link(name = "Carbon", kind = "framework")]
unsafe extern "C-unwind" {
    fn TISCopyCurrentKeyboardInputSource() -> Option<NonNull<CFType>>;
    fn TISCreateInputSourceList(
        properties: *const CFType,
        include_all_installed: bool,
    ) -> Option<NonNull<CFArray>>;
    fn TISGetInputSourceProperty(source: &CFType, key: &CFString) -> *const CFType;
    fn TISSelectInputSource(source: &CFType) -> i32;
    static kTISPropertyInputSourceID: &'static CFString;
    static kTISPropertyLocalizedName: &'static CFString;
    static kTISPropertyInputSourceCategory: &'static CFString;
    static kTISPropertyInputSourceIsSelectCapable: &'static CFString;
    static kTISCategoryKeyboardInputSource: &'static CFString;
    static kTISNotifyEnabledKeyboardInputSourcesChanged: &'static CFString;
}

fn current() -> Option<CFRetained<CFType>> {
    // SAFETY: TISCopy follows the Create Rule, so its pointer carries one retain.
    unsafe { TISCopyCurrentKeyboardInputSource().map(|value| CFRetained::from_raw(value)) }
}

fn property<'a>(source: &'a CFType, key: &CFString) -> Option<&'a CFType> {
    // SAFETY: TIS properties are untyped CF values borrowed from the input source.
    unsafe { TISGetInputSourceProperty(source, key).as_ref() }
}

fn identifier(source: &CFType) -> Option<String> {
    // SAFETY: this is an exported Carbon CFString constant.
    let key = unsafe { kTISPropertyInputSourceID };
    property(source, key)?
        .downcast_ref::<CFString>()
        .map(ToString::to_string)
}

/// Enabled, selectable keyboard input sources, by ID and localized name.
pub fn options() -> Vec<(String, String)> {
    crate::main_thread();
    // SAFETY: no filter means every enabled source. The Create Rule transfers ownership.
    let Some(sources) = (unsafe {
        TISCreateInputSourceList(std::ptr::null(), false).map(|value| CFRetained::from_raw(value))
    }) else {
        return Vec::new();
    };
    // SAFETY: all four values are exported Carbon CFString constants.
    let (category, keyboard, selectable, name) = unsafe {
        (
            kTISPropertyInputSourceCategory,
            kTISCategoryKeyboardInputSource,
            kTISPropertyInputSourceIsSelectCapable,
            kTISPropertyLocalizedName,
        )
    };
    // SAFETY: TIS defines the array's items as TISInputSource objects (CFTypes).
    let sources = unsafe { sources.cast_unchecked::<CFType>() };
    sources
        .iter()
        .filter_map(|source| {
            let source = &*source;
            if property(source, category)?.downcast_ref::<CFString>()? != keyboard
                || !property(source, selectable)?
                    .downcast_ref::<CFBoolean>()?
                    .value()
            {
                return None;
            }
            let title = property(source, name)?
                .downcast_ref::<CFString>()?
                .to_string();
            Some((identifier(source)?, title))
        })
        .collect()
}

/// Calls back on the main queue when the enabled sources change.
pub fn on_options_changed(callback: impl Fn() + 'static) {
    crate::main_thread();
    let block = RcBlock::new(move |_: NonNull<NSNotification>| callback());
    // SAFETY: the name is Carbon's notification constant and the block runs on the main queue.
    unsafe {
        NSDistributedNotificationCenter::defaultCenter()
            .addObserverForName_object_queue_usingBlock(
                Some(kTISNotifyEnabledKeyboardInputSourcesChanged.as_ref()),
                None,
                Some(&NSOperationQueue::mainQueue()),
                &block,
            );
    }
}

/// Restores the previous source when the launcher is dismissed, if the user left ours selected.
pub struct Session {
    previous: CFRetained<CFType>,
    preferred: String,
    applied: bool,
}

impl Session {
    pub fn begin(preferred: &str) -> Option<Self> {
        crate::main_thread();
        let previous = current()?;
        (identifier(&previous).as_deref() != Some(preferred)).then(|| Self {
            previous,
            preferred: preferred.to_owned(),
            applied: false,
        })
    }

    pub fn apply(&mut self, panel: &crate::Panel) {
        if let Some(context) = panel
            .window
            .contentView()
            .and_then(|view| view.inputContext())
        {
            context.setSelectedKeyboardInputSource(Some(&NSString::from_str(&self.preferred)));
            self.applied = true;
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        if self.applied
            && current().and_then(|source| identifier(&source)).as_deref() == Some(&self.preferred)
        {
            // SAFETY: the object came from TIS and is retained for this session.
            unsafe { TISSelectInputSource(&self.previous) };
        }
    }
}
