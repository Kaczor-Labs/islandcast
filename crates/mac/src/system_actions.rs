// Ported from Tinycast (https://github.com/abue-ammar/tinycast), commit
// ea30b309809b1337a7716c4239a28a119d831fc5,
// Tinycast/Features/SystemActions/Service/SystemActionRunner.swift and
// SystemActionRunner+Microphone.swift. AGPL-3.0-or-later.
//
// Changed in the port: Accessibility is checked without the system prompt, and the app
// handles the volume overlay.

//! Runs a system action. Every function here acts on the real Mac; the launcher's rules decide
//! what to run and are tested in `core` without calling any of this.

use std::ffi::{CStr, c_char, c_int, c_void};
use std::process::{Command, Output};
use std::sync::{Mutex, mpsc};
use std::time::Duration;

use block2::RcBlock;
use islandcast_core::launcher::system_action::{Feedback, SystemAction, arguments};
use islandcast_core::system_monitor::VolumeFlags;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{AnyThread, msg_send};
use objc2_app_kit::{
    NSApplicationActivationOptions, NSApplicationActivationPolicy, NSRunningApplication,
    NSWorkspace, NSWorkspaceOpenConfiguration,
};
use objc2_core_foundation::{CFPreferencesGetAppBooleanValue, CFString};
use objc2_foundation::{
    NSAppleEventDescriptor, NSAppleScript, NSArray, NSDictionary, NSError, NSFileManager, NSNumber,
    NSString, NSURL, NSURLVolumeIsEjectableKey, NSURLVolumeIsInternalKey, NSURLVolumeIsLocalKey,
    NSURLVolumeIsRootFileSystemKey, NSUserDefaults, NSVolumeEnumerationOptions,
};

use crate::applications::quit_all_applications;

/// Why an action did not run, in words the user can act on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Failure {
    pub message: String,
    /// The System Settings page that fixes it, when one does.
    pub settings_url: Option<&'static str>,
}

const ACCESSIBILITY_SETTINGS: &str =
    "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility";
const AUTOMATION_SETTINGS: &str =
    "x-apple.systempreferences:com.apple.preference.security?Privacy_Automation";
const BLUETOOTH_SETTINGS: &str =
    "x-apple.systempreferences:com.apple.preference.security?Privacy_Bluetooth";

fn failure(message: impl Into<String>) -> Failure {
    Failure {
        message: message.into(),
        settings_url: None,
    }
}

fn feedback(title: &str, is_no_op: bool) -> Option<Feedback> {
    Some(Feedback {
        title: title.to_owned(),
        is_no_op,
    })
}

fn toggle_feedback(on: bool, enabled: &str, disabled: &str) -> Option<Feedback> {
    feedback(if on { enabled } else { disabled }, false)
}

/// Runs `action` now, without asking. It blocks until the action is done, so call it off the
/// main thread; dismissing notifications alone can take seconds.
/// `quit_targets` are the process IDs Quit All Applications counted when it asked.
pub fn run_system_action(
    action: SystemAction,
    previous_app_pid: Option<i32>,
    quit_targets: &[i32],
) -> Result<Option<Feedback>, Failure> {
    if let Some(volume) = action.volume() {
        set_volume(volume)?;
        return Ok(None);
    }
    match action {
        SystemAction::LockScreen => lock_screen()?,
        SystemAction::Sleep => run_process(arguments::PMSET, arguments::SLEEP)?,
        SystemAction::SleepDisplays => run_process(arguments::PMSET, arguments::SLEEP_DISPLAYS)?,
        SystemAction::Restart => {
            run_apple_script(
                "tell application \"System Events\" to restart with state saving preference",
            )?;
        }
        SystemAction::ShutDown => {
            run_apple_script(
                "tell application \"System Events\" to shut down with state saving preference",
            )?;
        }
        SystemAction::LogOut => {
            run_apple_script(arguments::LOG_OUT)?;
        }
        SystemAction::ShowScreenSaver => {
            if !std::path::Path::new(arguments::SCREEN_SAVER_ENGINE).exists() {
                return Err(failure("The macOS screen saver could not be found."));
            }
            launch_workspace_application(arguments::SCREEN_SAVER_ENGINE, &[])?;
        }
        SystemAction::ShowDesktop => {
            // LaunchServices passes the argument to Mission Control. The binary cannot be spawned.
            launch_workspace_application(arguments::MISSION_CONTROL, arguments::SHOW_DESKTOP)?;
        }
        SystemAction::ToggleAppearance => {
            let dark = run_apple_script(arguments::TOGGLE_APPEARANCE)?.booleanValue() != 0;
            return Ok(toggle_feedback(dark, "Dark Appearance", "Light Appearance"));
        }
        SystemAction::ToggleStageManager => {
            let on = toggle_preference(arguments::Preference::StageManager)?;
            return Ok(toggle_feedback(on, "Stage Manager On", "Stage Manager Off"));
        }
        SystemAction::ToggleHiddenFiles => {
            let shown = toggle_preference(arguments::Preference::HiddenFiles)?;
            let output = process(arguments::KILLALL, arguments::RELAUNCH_FINDER)?;
            if !matches!(output.status.code(), Some(0 | 1)) {
                return Err(process_failure(output, arguments::KILLALL));
            }
            return Ok(toggle_feedback(
                shown,
                "Hidden Files Shown",
                "Hidden Files Hidden",
            ));
        }
        SystemAction::HideOtherApps => hide_other_apps(previous_app_pid),
        SystemAction::UnhideAllApps => return Ok(unhide_all_apps()),
        SystemAction::ToggleBluetooth => {
            let on = toggle_bluetooth()?;
            return Ok(toggle_feedback(on, "Bluetooth On", "Bluetooth Off"));
        }
        SystemAction::ToggleMute => toggle_mute()?,
        SystemAction::ToggleMicrophoneMute => return toggle_microphone_mute(),
        SystemAction::OpenTrash => {
            let trash = std::env::var("HOME").unwrap_or_default() + "/.Trash";
            let url = NSURL::fileURLWithPath_isDirectory(&NSString::from_str(&trash), true);
            if !NSWorkspace::sharedWorkspace().openURL(&url) {
                return Err(failure("Finder could not open the Trash."));
            }
        }
        SystemAction::EmptyTrash => {
            if run_apple_script("tell application \"Finder\" to count items of trash")?.int32Value()
                == 0
            {
                return Ok(feedback("Trash Is Already Empty", true));
            }
            run_apple_script("tell application \"Finder\" to empty trash")?;
            return Ok(feedback("Trash Emptied", false));
        }
        SystemAction::EjectAllDisks => {
            return Ok(match eject_all_disks()? {
                0 => feedback("No Disks to Eject", true),
                1 => feedback("1 Disk Ejected", false),
                count => feedback(&format!("{count} Disks Ejected"), false),
            });
        }
        SystemAction::QuitAllApps => quit_all_applications(quit_targets),
        SystemAction::DismissNotifications => {
            return Ok(match dismiss_notifications()? {
                0 => feedback("No Notifications", true),
                _ => feedback("Notifications Dismissed", false),
            });
        }
        SystemAction::Volume0
        | SystemAction::Volume25
        | SystemAction::Volume50
        | SystemAction::Volume75
        | SystemAction::Volume100 => {}
        SystemAction::PlayPause | SystemAction::NextTrack | SystemAction::PreviousTrack => {
            return Err(failure("Run transport commands on the main thread."));
        }
        SystemAction::VolumeUp | SystemAction::VolumeDown | SystemAction::SetVolume => {
            return Err(failure("Use the display and sound audio owner."));
        }
    }
    Ok(None)
}

/// The application to preserve when hiding the other running applications.
pub fn frontmost_application_pid() -> Option<i32> {
    NSWorkspace::sharedWorkspace()
        .frontmostApplication()
        .map(|app| app.processIdentifier())
}

fn hide_other_apps(previous_app_pid: Option<i32>) {
    let own_bundle = NSRunningApplication::currentApplication().bundleIdentifier();
    let workspace = NSWorkspace::sharedWorkspace();
    for app in workspace.runningApplications().iter() {
        let pid = app.processIdentifier();
        if app.activationPolicy() == NSApplicationActivationPolicy::Regular
            && app.bundleIdentifier().as_deref() != own_bundle.as_deref()
            && Some(pid) != previous_app_pid
        {
            app.hide();
        }
    }
    if let Some(app) =
        previous_app_pid.and_then(NSRunningApplication::runningApplicationWithProcessIdentifier)
    {
        app.unhide();
        app.activateWithOptions(NSApplicationActivationOptions::empty());
    }
}

fn unhide_all_apps() -> Option<Feedback> {
    let mut found = false;
    for app in NSWorkspace::sharedWorkspace().runningApplications().iter() {
        if app.isHidden() {
            found = true;
            app.unhide();
        }
    }
    if found {
        feedback("All Apps Unhidden", false)
    } else {
        feedback("Nothing Was Hidden", true)
    }
}

fn launch_workspace_application(path: &str, args: &[&str]) -> Result<(), Failure> {
    let url = NSURL::fileURLWithPath_isDirectory(&NSString::from_str(path), true);
    let configuration = NSWorkspaceOpenConfiguration::new();
    if !args.is_empty() {
        let arguments: Vec<_> = args.iter().map(|arg| NSString::from_str(arg)).collect();
        configuration.setArguments(&NSArray::from_retained_slice(&arguments));
    }
    let (sender, receiver) = mpsc::channel();
    let completion = RcBlock::new(move |_: *mut NSRunningApplication, error: *mut NSError| {
        // SAFETY: AppKit passes a live NSError or null for the duration of this callback.
        let result = unsafe { error.as_ref() }.map_or(Ok(()), |error| {
            Err(failure(error.localizedDescription().to_string()))
        });
        let _ = sender.send(result);
    });
    NSWorkspace::sharedWorkspace().openApplicationAtURL_configuration_completionHandler(
        &url,
        &configuration,
        Some(&completion),
    );
    // AppKit runs the completion on a concurrent queue. The worker owns the receiver.
    drop(completion);
    receiver
        .recv()
        .map_err(|error| failure(format!("macOS did not report the launch result: {error}")))?
}

fn process(executable: &str, args: &[&str]) -> Result<Output, Failure> {
    Command::new(executable)
        .args(args)
        .output()
        .map_err(|error| {
            failure(format!(
                "{} could not start: {error}",
                executable_name(executable)
            ))
        })
}

fn run_process(executable: &str, args: &[&str]) -> Result<(), Failure> {
    let output = process(executable, args)?;
    if output.status.success() {
        Ok(())
    } else {
        Err(process_failure(output, executable))
    }
}

fn process_failure(output: Output, executable: &str) -> Failure {
    let stderr = String::from_utf8_lossy(&output.stderr);
    let detail = stderr.trim();
    if detail.is_empty() {
        let name = executable_name(executable);
        let status = output.status;
        failure(status.code().map_or_else(
            || format!("{name} exited with {status}."),
            |code| format!("{name} exited with status {code}."),
        ))
    } else {
        failure(detail)
    }
}

fn executable_name(executable: &str) -> &str {
    executable.rsplit('/').next().unwrap_or(executable)
}

fn toggle_preference(preference: arguments::Preference) -> Result<bool, Failure> {
    let (domain, key) = preference.domain_and_key();
    let domain = CFString::from_str(domain);
    let key = CFString::from_str(key);
    // SAFETY: both strings outlive the call and we do not need the optional validity output.
    let is_on = || unsafe { CFPreferencesGetAppBooleanValue(&key, &domain, std::ptr::null_mut()) };
    let current = is_on();
    run_process(arguments::DEFAULTS, &preference.toggle_arguments(current))?;
    if is_on() == current {
        return Err(failure("macOS did not save the requested setting."));
    }
    Ok(!current)
}

/// Finder's own "Show warning before emptying the Trash"; absent means it warns.
pub fn finder_warns_before_emptying_trash() -> bool {
    let finder = NSUserDefaults::initWithSuiteName(
        NSUserDefaults::alloc(),
        Some(&NSString::from_str("com.apple.finder")),
    );
    finder
        .and_then(|finder| finder.objectForKey(&NSString::from_str("WarnOnEmptyTrash")))
        .and_then(|value| value.downcast::<NSNumber>().ok())
        .is_none_or(|value| value.boolValue())
}

/// Opens a URL with whatever handles it: a System Settings page or a web page.
pub fn open_url(url: &str) {
    if let Some(url) = NSURL::URLWithString(&NSString::from_str(url)) {
        NSWorkspace::sharedWorkspace().openURL(&url);
    }
}

fn run_apple_script(source: &str) -> Result<Retained<NSAppleEventDescriptor>, Failure> {
    let Some(script) =
        NSAppleScript::initWithSource(NSAppleScript::alloc(), &NSString::from_str(source))
    else {
        return Err(failure("The system automation could not be prepared."));
    };
    let mut error: Option<Retained<NSDictionary<NSString, AnyObject>>> = None;
    // SAFETY: the selector takes a dictionary out-parameter. On failure it can return nil
    // despite the generated binding's nonnull return type.
    let result: Option<Retained<NSAppleEventDescriptor>> =
        unsafe { msg_send![&*script, executeAndReturnError: &mut error] };
    let Some(error) = error else {
        return result.ok_or_else(|| failure("Unknown automation error."));
    };
    let number = error
        .objectForKey(&NSString::from_str("NSAppleScriptErrorNumber"))
        .and_then(|number| number.downcast::<NSNumber>().ok())
        .map(|number| number.intValue());
    if number == Some(-1743) {
        return Err(Failure {
            message: "Allow Islandcast to control the requested app in Automation settings, then try again."
                .to_owned(),
            settings_url: Some(AUTOMATION_SETTINGS),
        });
    }
    let detail = error
        .objectForKey(&NSString::from_str("NSAppleScriptErrorMessage"))
        .and_then(|message| message.downcast::<NSString>().ok())
        .map_or_else(
            || "Unknown automation error.".to_owned(),
            |message| message.to_string(),
        );
    Err(failure(detail))
}

unsafe extern "C" {
    fn dlopen(path: *const c_char, mode: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
    fn dlclose(handle: *mut c_void) -> c_int;
}

fn lock_screen() -> Result<(), Failure> {
    const PATH: &CStr = c"/System/Library/PrivateFrameworks/login.framework/Versions/Current/login";
    const RTLD_NOW: c_int = 2;
    // SAFETY: the path and the symbol name are C strings; the handle is closed once below.
    let handle = unsafe { dlopen(PATH.as_ptr(), RTLD_NOW) };
    if handle.is_null() {
        return Err(failure("Screen locking is unavailable on this Mac."));
    }
    // SAFETY: as above.
    let symbol = unsafe { dlsym(handle, c"SACLockScreenImmediate".as_ptr()) };
    let result = if symbol.is_null() {
        Err(failure(
            "This macOS version does not expose screen locking.",
        ))
    } else {
        // SAFETY: the system's lock function takes no arguments and returns an `int`.
        let lock: extern "C" fn() -> i32 = unsafe { std::mem::transmute(symbol) };
        lock();
        Ok(())
    };
    // SAFETY: the handle came from `dlopen` above and is not used again.
    unsafe { dlclose(handle) };
    result
}

fn toggle_bluetooth() -> Result<bool, Failure> {
    // SAFETY: the framework path is a NUL-terminated static string.
    let handle = unsafe {
        dlopen(
            c"/System/Library/Frameworks/IOBluetooth.framework/IOBluetooth".as_ptr(),
            libc::RTLD_NOW,
        )
    };
    if handle.is_null() {
        return Err(failure("Bluetooth control is unavailable on this Mac."));
    }
    let result = (|| {
        // SAFETY: the names are NUL-terminated and the handle remains open until the polling ends.
        let (available, get_power, set_power) = unsafe {
            (
                dlsym(handle, c"IOBluetoothPreferencesAvailable".as_ptr()),
                dlsym(
                    handle,
                    c"IOBluetoothPreferenceGetControllerPowerState".as_ptr(),
                ),
                dlsym(
                    handle,
                    c"IOBluetoothPreferenceSetControllerPowerState".as_ptr(),
                ),
            )
        };
        if available.is_null() || get_power.is_null() || set_power.is_null() {
            return Err(failure(
                "This macOS version does not expose Bluetooth power control.",
            ));
        }
        // SAFETY: these are the IOBluetooth entry points with the signatures used by Tinycast.
        let available: extern "C" fn() -> i32 = unsafe { std::mem::transmute(available) };
        let get_power: extern "C" fn() -> i32 = unsafe { std::mem::transmute(get_power) };
        let set_power: extern "C" fn(i32) = unsafe { std::mem::transmute(set_power) };
        let bluetooth_failure = |message: &str| Failure {
            message: message.to_owned(),
            settings_url: Some(BLUETOOTH_SETTINGS),
        };
        if available() == 0 {
            return Err(bluetooth_failure("No Bluetooth controller is available."));
        }
        let requested = i32::from(get_power() == 0);
        set_power(requested);
        for _ in 0..20 {
            std::thread::sleep(Duration::from_millis(100));
            if get_power() == requested {
                return Ok(requested == 1);
            }
        }
        Err(bluetooth_failure(
            "Bluetooth did not change state. Check Islandcast’s Bluetooth permission.",
        ))
    })();
    // SAFETY: the handle came from dlopen and none of its symbols escape the call above.
    unsafe { dlclose(handle) };
    result
}

#[repr(C)]
struct AudioAddress {
    selector: u32,
    scope: u32,
    element: u32,
}

const fn four(code: &[u8; 4]) -> u32 {
    u32::from_be_bytes(*code)
}

const SYSTEM_OBJECT: u32 = 1;
const ELEMENT_MAIN: u32 = 0;
const SCOPE_GLOBAL: u32 = four(b"glob");
const SCOPE_OUTPUT: u32 = four(b"outp");
const DEFAULT_OUTPUT_DEVICE: u32 = four(b"dOut");
const VOLUME_SCALAR: u32 = four(b"volm");
const MUTE: u32 = four(b"mute");
const PREFERRED_STEREO_CHANNELS: u32 = four(b"dch2");

#[link(name = "CoreAudio", kind = "framework")]
unsafe extern "C" {
    fn AudioObjectHasProperty(object: u32, address: *const AudioAddress) -> u8;
    fn AudioObjectIsPropertySettable(
        object: u32,
        address: *const AudioAddress,
        settable: *mut u8,
    ) -> i32;
    fn AudioObjectGetPropertyData(
        object: u32,
        address: *const AudioAddress,
        qualifier_size: u32,
        qualifier: *const c_void,
        size: *mut u32,
        data: *mut c_void,
    ) -> i32;
    fn AudioObjectSetPropertyData(
        object: u32,
        address: *const AudioAddress,
        qualifier_size: u32,
        qualifier: *const c_void,
        size: u32,
        data: *const c_void,
    ) -> i32;
}

fn has(device: u32, address: &AudioAddress) -> bool {
    // SAFETY: the address outlives the call.
    unsafe { AudioObjectHasProperty(device, address) != 0 }
}

/// Reads a property whose value is exactly one `Value`.
fn read<Value: Copy>(device: u32, address: &AudioAddress, mut value: Value) -> Option<Value> {
    let mut size = u32::try_from(size_of::<Value>()).ok()?;
    // SAFETY: `value` is `size` bytes of plain data and outlives the call.
    let status = unsafe {
        AudioObjectGetPropertyData(
            device,
            address,
            0,
            std::ptr::null(),
            &mut size,
            (&raw mut value).cast(),
        )
    };
    (status == 0).then_some(value)
}

fn write<Value: Copy>(device: u32, address: &AudioAddress, value: Value) -> i32 {
    let size = u32::try_from(size_of::<Value>()).unwrap_or(0);
    // SAFETY: `value` is `size` bytes of plain data and outlives the call.
    unsafe {
        AudioObjectSetPropertyData(
            device,
            address,
            0,
            std::ptr::null(),
            size,
            (&raw const value).cast(),
        )
    }
}

fn volume_address(element: u32) -> AudioAddress {
    AudioAddress {
        selector: VOLUME_SCALAR,
        scope: SCOPE_OUTPUT,
        element,
    }
}

const MUTE_ADDRESS: AudioAddress = AudioAddress {
    selector: MUTE,
    scope: SCOPE_OUTPUT,
    element: ELEMENT_MAIN,
};

const NO_SOFTWARE_VOLUME: &str = "The current audio output does not support software volume.";

fn default_output_device() -> Result<u32, Failure> {
    let address = AudioAddress {
        selector: DEFAULT_OUTPUT_DEVICE,
        scope: SCOPE_GLOBAL,
        element: ELEMENT_MAIN,
    };
    read(SYSTEM_OBJECT, &address, 0_u32)
        .filter(|&device| device != 0)
        .ok_or_else(|| failure("No audio output device is available."))
}

/// The master control when the device has one, else its stereo pair.
fn volume_elements(device: u32) -> Result<Vec<u32>, Failure> {
    if has(device, &volume_address(ELEMENT_MAIN)) {
        return Ok(vec![ELEMENT_MAIN]);
    }
    let stereo = AudioAddress {
        selector: PREFERRED_STEREO_CHANNELS,
        scope: SCOPE_OUTPUT,
        element: ELEMENT_MAIN,
    };
    let channels = read(device, &stereo, [1_u32, 2]).unwrap_or([1, 2]);
    let elements: Vec<u32> = channels
        .into_iter()
        .filter(|&channel| has(device, &volume_address(channel)))
        .collect();
    if elements.is_empty() {
        return Err(failure(NO_SOFTWARE_VOLUME));
    }
    Ok(elements)
}

/// Averaged across channels without a master, so a pair reads as one level.
fn current_volume(device: u32) -> Result<f32, Failure> {
    let elements = volume_elements(device)?;
    let mut total = 0.0;
    for &element in &elements {
        total += read(device, &volume_address(element), 0.0_f32)
            .ok_or_else(|| failure(NO_SOFTWARE_VOLUME))?;
    }
    #[expect(
        clippy::cast_precision_loss,
        reason = "a device has one or two volume elements"
    )]
    Ok(total / elements.len() as f32)
}

fn set_volume(requested: f32) -> Result<(), Failure> {
    let device = default_output_device()?;
    let value = requested.clamp(0.0, 1.0);
    for element in volume_elements(device)? {
        let address = volume_address(element);
        let mut settable = 0_u8;
        // SAFETY: both pointers outlive the call.
        let status =
            unsafe { AudioObjectIsPropertySettable(device, &raw const address, &raw mut settable) };
        if status != 0 || settable == 0 {
            return Err(failure(
                "The current audio output volume is controlled externally.",
            ));
        }
        let status = write(device, &address, value);
        if status != 0 {
            return Err(failure(format!(
                "macOS could not change the output volume (error {status})."
            )));
        }
    }
    if value > 0.0 {
        // Best effort, as in the source: the level is already set.
        let _ = set_muted(false, device);
    }
    Ok(())
}

/// What to restore after a device without a mute control was parked at zero.
static LAST_NON_ZERO_VOLUME: Mutex<f32> = Mutex::new(0.5);

fn last_non_zero_volume() -> std::sync::MutexGuard<'static, f32> {
    LAST_NON_ZERO_VOLUME.lock().expect("lock poisoned")
}

fn toggle_mute() -> Result<(), Failure> {
    let device = default_output_device()?;
    if has(device, &MUTE_ADDRESS)
        && let Some(muted) = read(device, &MUTE_ADDRESS, 0_u32)
    {
        return set_muted(muted == 0, device);
    }
    // No mute control: park the volume at zero and restore it afterwards.
    let current = current_volume(device)?;
    if current > 0.0 {
        *last_non_zero_volume() = current;
        return set_volume(0.0);
    }
    let restored = *last_non_zero_volume();
    set_volume(restored)
}

// The coordinator ignores a second press while the microphone is acknowledging the first.
static MICROPHONE_TOGGLE: Mutex<()> = Mutex::new(());

fn toggle_microphone_mute() -> Result<Option<Feedback>, Failure> {
    let _active = match MICROPHONE_TOGGLE.try_lock() {
        Ok(active) => active,
        Err(std::sync::TryLockError::WouldBlock) => return Ok(None),
        Err(std::sync::TryLockError::Poisoned(_)) => {
            return Err(failure("Microphone control is unavailable."));
        }
    };
    let default_input = AudioAddress {
        selector: four(b"dIn "),
        scope: SCOPE_GLOBAL,
        element: ELEMENT_MAIN,
    };
    let device = read(SYSTEM_OBJECT, &default_input, 0_u32)
        .filter(|&device| device != 0)
        .ok_or_else(|| failure("No audio input device is available."))?;
    let address = AudioAddress {
        selector: MUTE,
        scope: four(b"inpt"),
        element: ELEMENT_MAIN,
    };
    if !has(device, &address) {
        return Err(failure(
            "The current microphone does not support software mute.",
        ));
    }
    let mut settable = 0_u8;
    // SAFETY: the property address and the out-parameter are valid for this call.
    let status =
        unsafe { AudioObjectIsPropertySettable(device, &raw const address, &raw mut settable) };
    if status != 0 || settable == 0 {
        return Err(failure(
            "The current microphone mute is controlled externally.",
        ));
    }
    let muted = || -> Result<bool, Failure> {
        let mut value = 0_u32;
        let mut size = u32::BITS / 8;
        // SAFETY: the address, byte count and UInt32 output buffer live through the call.
        let status = unsafe {
            AudioObjectGetPropertyData(
                device,
                &raw const address,
                0,
                std::ptr::null(),
                &raw mut size,
                (&raw mut value).cast(),
            )
        };
        if status != 0 {
            return Err(failure(format!(
                "macOS could not read microphone mute (error {status})."
            )));
        }
        Ok(value != 0)
    };
    let requested = !muted()?;
    let status = write(device, &address, u32::from(requested));
    if status != 0 {
        return Err(failure(format!(
            "macOS could not change microphone mute (error {status})."
        )));
    }
    // The device applies writes asynchronously, so report success only after readback.
    for attempt in 0..=10 {
        if muted()? == requested {
            return Ok(toggle_feedback(
                requested,
                "Microphone Muted",
                "Microphone Unmuted",
            ));
        }
        if attempt < 10 {
            std::thread::sleep(Duration::from_millis(50));
        }
    }
    Err(failure(
        "The microphone did not confirm the mute change. Try again.",
    ))
}

fn set_muted(muted: bool, device: u32) -> Result<(), Failure> {
    if !has(device, &MUTE_ADDRESS) {
        if !muted {
            return Ok(());
        }
        let current = current_volume(device)?;
        if current > 0.0 {
            *last_non_zero_volume() = current;
        }
        return set_volume(0.0);
    }
    let status = write(device, &MUTE_ADDRESS, u32::from(muted));
    if status != 0 {
        return Err(failure(format!(
            "macOS could not change mute state (error {status})."
        )));
    }
    Ok(())
}

pub(crate) fn mounted_volumes() -> Vec<Retained<NSURL>> {
    NSFileManager::defaultManager()
        .mountedVolumeURLsIncludingResourceValuesForKeys_options(
            None,
            NSVolumeEnumerationOptions::SkipHiddenVolumes,
        )
        .map(|volumes| volumes.to_vec())
        .unwrap_or_default()
}

pub(crate) fn mounted_volume_exists(url: &NSURL) -> bool {
    let path = url.path().map(|path| path.to_string());
    mounted_volumes()
        .iter()
        .any(|mounted| mounted.path().map(|path| path.to_string()) == path)
}

/// What macOS says about a mounted volume; `None` when it would not say anything.
pub(crate) fn volume_flags(url: &NSURL) -> Option<VolumeFlags> {
    // SAFETY: reading Foundation constants.
    let (ejectable, internal, local, root) = unsafe {
        (
            NSURLVolumeIsEjectableKey,
            NSURLVolumeIsInternalKey,
            NSURLVolumeIsLocalKey,
            NSURLVolumeIsRootFileSystemKey,
        )
    };
    let keys = NSArray::from_slice(&[ejectable, internal, local, root]);
    let values = url.resourceValuesForKeys_error(&keys).ok()?;
    let flag = |key| {
        values
            .objectForKey(key)
            .and_then(|value| value.downcast::<NSNumber>().ok())
            .map(|value| value.boolValue())
    };
    Some(VolumeFlags {
        ejectable: flag(ejectable),
        internal: flag(internal),
        local: flag(local),
        root: flag(root),
    })
}

fn eject_all_disks() -> Result<usize, Failure> {
    let mut failures = Vec::new();
    let mut ejected = 0;
    for url in mounted_volumes() {
        // A dock's fixed-media drive is external but not ejectable, so external alone qualifies.
        if !volume_flags(&url).is_some_and(VolumeFlags::is_ejectable) {
            continue;
        }
        // Ejecting one volume takes the device, so a vanished sibling is done.
        if !mounted_volume_exists(&url) {
            continue;
        }
        match NSWorkspace::sharedWorkspace().unmountAndEjectDeviceAtURL_error(&url) {
            Ok(()) => ejected += 1,
            // An eject that errors yet leaves no mount behind still took the volume offline.
            Err(_) if !mounted_volume_exists(&url) => ejected += 1,
            Err(error) => {
                let name = url
                    .lastPathComponent()
                    .map(|name| name.to_string())
                    .unwrap_or_default();
                failures.push(format!("{name}: {}", error.localizedDescription()));
            }
        }
    }
    if failures.is_empty() {
        Ok(ejected)
    } else {
        Err(failure(format!(
            "Some disks could not be ejected:\n\n{}",
            failures.join("\n")
        )))
    }
}

#[link(name = "ApplicationServices", kind = "framework")]
unsafe extern "C" {
    fn AXIsProcessTrusted() -> bool;
    fn AXUIElementCreateApplication(pid: i32) -> *mut AnyObject;
    fn AXUIElementCopyAttributeValue(
        element: &AnyObject,
        attribute: &NSString,
        value: *mut *mut AnyObject,
    ) -> i32;
    fn AXUIElementCopyActionNames(element: &AnyObject, names: *mut *mut AnyObject) -> i32;
    fn AXUIElementPerformAction(element: &AnyObject, action: &NSString) -> i32;
}

const AX_SUCCESS: i32 = 0;
const AX_INVALID_UI_ELEMENT: i32 = -25202;

/// An accessibility value the caller owns. Core Foundation objects are Objective-C objects too,
/// so they are held, released and type-checked through `objc2`.
fn ax_attribute(element: &AnyObject, attribute: &str) -> Option<Retained<AnyObject>> {
    let mut value = std::ptr::null_mut();
    // SAFETY: `element` is a live accessibility element and `value` receives an owned object.
    let status = unsafe {
        AXUIElementCopyAttributeValue(element, &NSString::from_str(attribute), &raw mut value)
    };
    if status != AX_SUCCESS {
        return None;
    }
    // SAFETY: a "copy" function hands over one retain on a valid object, or null.
    unsafe { Retained::from_raw(value) }
}

fn first_notification(element: &Retained<AnyObject>, depth: usize) -> Option<Retained<AnyObject>> {
    if depth >= 20 {
        return None;
    }
    let subrole = ax_attribute(element, "AXSubrole")
        .and_then(|subrole| subrole.downcast::<NSString>().ok())
        .map(|subrole| subrole.to_string().to_lowercase());
    if subrole.is_some_and(|subrole| subrole.contains("notificationcenter")) {
        return Some(element.clone());
    }
    let children = ax_attribute(element, "AXChildren")?
        .downcast::<NSArray>()
        .ok()?;
    children
        .iter()
        .find_map(|child| first_notification(&child, depth + 1))
}

fn dismiss_action(notification: &AnyObject) -> Option<Retained<NSString>> {
    let mut names = std::ptr::null_mut();
    // SAFETY: as in `ax_attribute`.
    let status = unsafe { AXUIElementCopyActionNames(notification, &raw mut names) };
    if status != AX_SUCCESS {
        return None;
    }
    // SAFETY: as in `ax_attribute`.
    let names = unsafe { Retained::from_raw(names) }?
        .downcast::<NSArray>()
        .ok()?;
    names
        .iter()
        .filter_map(|name| name.downcast::<NSString>().ok())
        .find(|name| {
            let name = name.to_string();
            name.starts_with("Name:Close\n") || name.starts_with("Name:Clear All\n")
        })
}

fn dismiss_notifications() -> Result<usize, Failure> {
    // SAFETY: the call takes no arguments and only reads this process's trust.
    if !unsafe { AXIsProcessTrusted() } {
        return Err(Failure {
            message:
                "Allow Islandcast to control your Mac in Accessibility settings, then try again."
                    .to_owned(),
            settings_url: Some(ACCESSIBILITY_SETTINGS),
        });
    }
    let center = NSString::from_str("com.apple.notificationcenterui");
    let Some(app) =
        NSRunningApplication::runningApplicationsWithBundleIdentifier(&center).firstObject()
    else {
        return Ok(0);
    };
    // SAFETY: a "create" function hands over one retain on a valid object, or null.
    let Some(root) =
        (unsafe { Retained::from_raw(AXUIElementCreateApplication(app.processIdentifier())) })
    else {
        return Ok(0);
    };
    for dismissed in 0..100 {
        // The tree is rebuilt every pass: dismissing one notification invalidates its siblings.
        let Some(notification) = first_notification(&root, 0) else {
            return Ok(dismissed);
        };
        let Some(action) = dismiss_action(&notification) else {
            return Err(failure(
                "This version of Notification Center exposes no dismiss control Islandcast can use.",
            ));
        };
        // SAFETY: both arguments are live objects of the types the call expects.
        let result = unsafe { AXUIElementPerformAction(&notification, &action) };
        if result != AX_SUCCESS && result != AX_INVALID_UI_ELEMENT {
            return Err(failure(
                "Notification Center did not allow a notification to be dismissed.",
            ));
        }
        std::thread::sleep(Duration::from_millis(150));
    }
    Err(failure(
        "Some notifications remain after the safety limit was reached.",
    ))
}
