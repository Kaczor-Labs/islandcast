//! Now Playing on macOS: the music apps' playback announcements, and their AppleScript
//! snapshot and controls, run only when the user asks.

use std::io::Read;
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use islandcast_core::music::{Announcement, Control, Report, Source, key, snapshot_script};
use objc2::{rc::Retained, runtime::AnyObject};
use objc2_foundation::{NSDictionary, NSDistributedNotificationCenter, NSNumber, NSString};
use thiserror::Error;

use crate::{main_thread, notifications::Observers};

/// How long one AppleScript may take before it is stopped. An app that hangs, or a consent
/// prompt left open, costs at most this.
const SCRIPT_TIMEOUT: Duration = Duration::from_secs(2);
const SCRIPT_POLL: Duration = Duration::from_millis(10);

/// Receives the music apps' playback announcements until dropped. Nothing runs between them.
#[derive(Debug)]
pub struct Announcements {
    _observers: Observers,
}

impl Announcements {
    /// Calls `callback` on the main queue with each announcement the island understands.
    pub fn watch(callback: impl Fn(Report) + Send + Sync + 'static) -> Self {
        main_thread();
        let callback = Arc::new(callback);
        let center = NSDistributedNotificationCenter::defaultCenter().into_super();
        let mut observers = Observers::default();
        for source in Source::ALL {
            let callback = callback.clone();
            let name = NSString::from_str(source.announcement());
            observers.observe(&center, &name, move |notification| {
                let Some(info) = notification.userInfo() else {
                    return;
                };
                let text = |key: &str| string(&info, key);
                let (state, title, artist, album) = (
                    text(key::STATE),
                    text(key::TITLE),
                    text(key::ARTIST),
                    text(key::ALBUM),
                );
                let announcement = Announcement {
                    state: state.as_deref(),
                    title: title.as_deref(),
                    artist: artist.as_deref(),
                    album: album.as_deref(),
                    duration: number(&info, source.duration_key()),
                    position: number(&info, key::POSITION),
                };
                if let Some(report) = Report::from_announcement(source, &announcement) {
                    callback(report);
                }
            });
        }
        Self {
            _observers: observers,
        }
    }
}

fn value(info: &NSDictionary, key: &str) -> Option<Retained<AnyObject>> {
    info.objectForKey(&NSString::from_str(key))
}

fn string(info: &NSDictionary, key: &str) -> Option<String> {
    value(info, key)?
        .downcast::<NSString>()
        .ok()
        .map(|text| text.to_string())
}

fn number(info: &NSDictionary, key: &str) -> Option<f64> {
    value(info, key)?
        .downcast::<NSNumber>()
        .ok()
        .map(|number| number.doubleValue())
}

/// Why a control did not reach the app.
#[derive(Debug, Error)]
pub enum ControlError {
    #[error("osascript could not start")]
    Spawn,
    #[error("the app did not answer within {SCRIPT_TIMEOUT:?}")]
    TimedOut,
    #[error("the app refused the command")]
    Refused,
}

/// Reads what `source` is playing. `None` when it is closed, stopped by the timeout, or the
/// user has not allowed Automation. Blocks for up to two seconds: call it off the main thread.
pub fn snapshot(source: Source) -> Option<Report> {
    let output = osascript(&snapshot_script(source)).ok()?;
    Report::from_snapshot(source, &output)
}

/// Sends `control` to `source` if it is running. Blocks for up to two seconds: call it off the
/// main thread.
///
/// # Errors
///
/// Returns why osascript failed or did not finish in time.
pub fn send(control: Control, source: Source) -> Result<(), ControlError> {
    osascript(&control.script(source)).map(drop)
}

/// Runs one script and returns its output, stopping it at the timeout.
fn osascript(script: &str) -> Result<String, ControlError> {
    let mut child = Command::new("/usr/bin/osascript")
        .args(["-e", script])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| ControlError::Spawn)?;
    let deadline = Instant::now() + SCRIPT_TIMEOUT;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < deadline => thread::sleep(SCRIPT_POLL),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(ControlError::TimedOut);
            }
        }
    };
    if !status.success() {
        return Err(ControlError::Refused);
    }
    // The output is a few short fields, well inside the pipe's buffer, so it is read after exit.
    let mut output = String::new();
    if let Some(mut stdout) = child.stdout.take() {
        let _ = stdout.read_to_string(&mut output);
    }
    Ok(output)
}
