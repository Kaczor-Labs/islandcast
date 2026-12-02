// Playback rules derived from Vorssaint Utils, GPL-3.0-or-later,
// Sources/Vorssaint/Services/Audio/MusicLaunchBlocker.swift, faada18d.

use islandcast_core::display_sound::LastPlayer;
use objc2::rc::autoreleasepool;
use objc2_app_kit::NSRunningApplication;
use objc2_core_services::{
    AEDeterminePermissionToAutomateTarget, kAnyTransactionID, kAutoGenerateReturnID, typeWildCard,
};
use objc2_foundation::{NSAppleEventDescriptor, NSAppleEventSendOptions, NSString};
use thiserror::Error;

/// An already-running Spotify process identified without starting the app.
#[derive(Clone, Copy, Debug)]
pub struct SpotifyProcess(i32);

/// Why the Apple event could not resume Spotify.
#[derive(Debug, Error)]
pub enum ResumeError {
    #[error("Spotify resume cancelled")]
    Cancelled,
    #[error("Automation access to Spotify was refused")]
    AutomationRefused,
    #[error("Spotify play Apple event failed with status {0}")]
    Failed(isize),
}

impl SpotifyProcess {
    /// Finds the current Spotify process. A closed player has no resume target.
    pub fn running() -> Option<Self> {
        let bundle = NSString::from_str(LastPlayer::Spotify.bundle_id());
        let pid = NSRunningApplication::runningApplicationsWithBundleIdentifier(&bundle)
            .firstObject()?
            .processIdentifier();
        (pid > 0).then_some(Self(pid))
    }

    /// Requests Automation access if needed and sends a Play event to the captured PID.
    ///
    /// Call on a worker because the consent prompt waits for the user's response.
    ///
    /// # Errors
    ///
    /// Returns the reason Automation consent or the play command failed.
    pub fn resume(self, cancelled: impl Fn() -> bool) -> Result<(), ResumeError> {
        if cancelled() {
            return Err(ResumeError::Cancelled);
        }
        autoreleasepool(|_| {
            let target = NSAppleEventDescriptor::descriptorWithProcessIdentifier(self.0);
            let address = target.aeDesc();
            if address.is_null() {
                return Err(ResumeError::Failed(-50));
            }
            // SAFETY: The live descriptor owns the non-null address for the duration of the call.
            let status = unsafe {
                AEDeterminePermissionToAutomateTarget(address, typeWildCard, typeWildCard, true)
            };
            if cancelled() {
                return Err(ResumeError::Cancelled);
            }
            resume_status(status as isize)?;
            let event = NSAppleEventDescriptor::
                appleEventWithEventClass_eventID_targetDescriptor_returnID_transactionID(
                    u32::from_be_bytes(*b"spfy"),
                    u32::from_be_bytes(*b"Play"),
                    Some(&target),
                    kAutoGenerateReturnID as i16,
                    kAnyTransactionID,
                );
            if cancelled() {
                return Err(ResumeError::Cancelled);
            }
            let reply = event
                .sendEventWithOptions_timeout_error(
                    NSAppleEventSendOptions::WaitForReply | NSAppleEventSendOptions::NeverInteract,
                    2.0,
                )
                .map_err(|error| error.code());
            let status = match reply {
                Ok(reply) => reply
                    .paramDescriptorForKeyword(u32::from_be_bytes(*b"errn"))
                    .map_or(0, |error| error.int32Value() as isize),
                Err(status) => status,
            };
            resume_status(status)
        })
    }
}

/// Opens the Automation pane after the user activates the refusal notice.
pub fn open_automation_settings() {
    crate::open_url("x-apple.systempreferences:com.apple.preference.security?Privacy_Automation");
}

fn resume_status(status: isize) -> Result<(), ResumeError> {
    match status {
        0 => Ok(()),
        -1743 | -1744 => Err(ResumeError::AutomationRefused),
        status => Err(ResumeError::Failed(status)),
    }
}
