// Ported from the Swift capture reference, ScreenRecording/Service/{RecordingCaptureEngine,
// RecordingExporter,RecordingSystem+Live}.swift (fa0347111a49e004c6fe2ea2f0491eb41c5d1b1b).
// AGPL-3.0-or-later. The ScreenCaptureKit file output supplies the encoder and audio tracks.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

use block2::RcBlock;
use islandcast_core::capture::{
    Cancellation, Codec, Container, Image, RECORDING_NAME_FORMAT, RecordingSettings,
    RecordingTarget, RecordingTargets, Trim, WindowSharing, recording_export_stem, recording_size,
};
use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::{AnyClass, ProtocolObject};
use objc2::{AnyThread, DefinedClass, MainThreadMarker, define_class};
use objc2_app_kit::NSPasteboard;
use objc2_av_foundation::{
    AVAssetExportPresetHighestQuality, AVAssetExportPresetPassthrough, AVAssetExportSession,
    AVAssetExportSessionStatus, AVAssetImageGenerator, AVAuthorizationStatus, AVCaptureDevice,
    AVFileType, AVFileTypeMPEG4, AVFileTypeQuickTimeMovie, AVMediaTypeAudio, AVURLAsset,
    AVVideoCodecTypeH264, AVVideoCodecTypeHEVC,
};
use objc2_core_foundation::{CGPoint, CGRect, CGSize};
use objc2_core_media::{CMTime, CMTimeRange};
use objc2_foundation::{
    NSActivityOptions, NSArray, NSError, NSFileManager, NSObject, NSObjectProtocol, NSProcessInfo,
    NSSearchPathDirectory, NSSearchPathDomainMask, NSURL, ns_string,
};
use objc2_screen_capture_kit::{
    SCCaptureResolutionType, SCContentFilter, SCRecordingOutput, SCRecordingOutputConfiguration,
    SCRecordingOutputDelegate, SCStream, SCStreamConfiguration, SCStreamDelegate,
};
use uuid::Uuid;

pub use super::recording_events::StopReason;
use super::recording_events::{
    NativeEvent, Output, decode_filmstrip, disk_stop, wait_for_microphone, wait_for_output,
};
pub use super::recording_file::rescue_export;
use super::recording_file::{
    clipboard_folder, persist_export, recover_pending_recordings, stage_whole_recording,
    staging_folder,
};
use super::{file_path, file_url, screen};

const NATIVE_TIMEOUT: Duration = Duration::from_secs(30);
const MINIMUM_START: u64 = 2_000_000_000;

#[derive(Clone, Copy, Debug, thiserror::Error)]
pub enum Error {
    #[error("Screen Recording requires macOS 15 or later.")]
    Unsupported,
    #[error("Screen Recording access is required.")]
    Permission,
    #[error("Microphone access is required.")]
    Microphone,
    #[error("No microphone is available.")]
    NoMicrophone,
    #[error("Nothing to record there.")]
    Unavailable,
    #[error("Could not record the screen.")]
    Capture,
    #[error("Recording canceled.")]
    Cancelled,
    #[error("The recording is empty.")]
    Empty,
    #[error("Not enough disk space to record.")]
    Disk,
    #[error("Could not save the recording.")]
    Save,
    #[error("Could not copy to clipboard.")]
    Clipboard,
}

#[derive(Debug)]
pub struct Clip {
    pub path: PathBuf,
    pub trim: Trim,
    pub stop_reason: StopReason,
}

#[derive(Debug)]
pub enum Event {
    Started,
    Finished(Result<Clip, Error>),
}

#[derive(Debug)]
pub struct Recording {
    stop: Sender<NativeEvent>,
    cancellation: Cancellation,
    events: Receiver<Event>,
}

impl Recording {
    /// Start a ScreenCaptureKit recording on a worker and report lifecycle events to the app.
    pub fn start(
        target: RecordingTarget,
        settings: RecordingSettings,
        directory: PathBuf,
        sharing: WindowSharing,
    ) -> Result<Self, Error> {
        if !is_supported() {
            return Err(Error::Unsupported);
        }
        let (stop, commands) = mpsc::channel();
        let cancellation = Cancellation::default();
        let input = RecordingInput {
            send: stop.clone(),
            events: commands,
            cancellation: cancellation.clone(),
        };
        let (send, events) = mpsc::channel();
        std::thread::Builder::new()
            .name("screen-recording".into())
            .spawn(move || {
                let result = autoreleasepool(|_| {
                    record(target, &settings, &directory, sharing, &send, &input)
                });
                let _ = send.send(Event::Finished(result));
            })
            .map_err(|_| Error::Capture)?;
        Ok(Self {
            stop,
            events,
            cancellation,
        })
    }

    /// Ask the worker to stop and finalize the movie.
    pub fn stop(&self) {
        self.cancellation.cancel();
        let _ = self.stop.send(NativeEvent::Stop);
    }

    /// Poll the worker; a disappeared worker fails the outstanding recording.
    pub fn event(&self) -> Option<Event> {
        match self.events.try_recv() {
            Ok(event) => Some(event),
            Err(mpsc::TryRecvError::Empty) => None,
            Err(mpsc::TryRecvError::Disconnected) => Some(Event::Finished(Err(Error::Capture))),
        }
    }
}

impl Drop for Recording {
    fn drop(&mut self) {
        self.stop();
    }
}

/// ScreenCaptureKit's integrated recording output first ships in macOS 15.
pub fn is_supported() -> bool {
    AnyClass::get(c"SCRecordingOutput").is_some()
}

/// Discover recordable windows and connected displays without capturing any pixels.
pub fn targets() -> Result<RecordingTargets, Error> {
    autoreleasepool(|_| {
        let content = screen::shareable().map_err(|_| Error::Unavailable)?;
        // SAFETY: All getters read a live, immutable ScreenCaptureKit snapshot on this worker.
        let (mut displays, recordable) = unsafe {
            let displays = content
                .displays()
                .iter()
                .map(|display| (display.displayID(), screen::rect(display.frame())))
                .collect::<Vec<_>>();
            let recordable = content
                .windows()
                .iter()
                .map(|window| window.windowID())
                .collect::<std::collections::HashSet<_>>();
            (displays, recordable)
        };
        let primary = objc2_core_graphics::CGMainDisplayID();
        displays.sort_by_key(|(id, _)| *id != primary);
        let windows = screen::front_to_back()
            .into_iter()
            .filter(|item| item.owner != std::process::id() && recordable.contains(&item.window.id))
            .map(|item| item.window)
            .collect();
        if displays.is_empty() {
            return Err(Error::Unavailable);
        }
        Ok(RecordingTargets { displays, windows })
    })
}

define_class!(
    #[unsafe(super(NSObject))]
    #[ivars = Sender<NativeEvent>]
    struct Delegate;

    unsafe impl NSObjectProtocol for Delegate {}

    // SAFETY: The callbacks only send events through a thread-safe channel.
    unsafe impl SCRecordingOutputDelegate for Delegate {
        #[unsafe(method(recordingOutputDidStartRecording:))]
        fn started(&self, _: &SCRecordingOutput) {
            let _ = self.ivars().send(NativeEvent::Started);
        }

        #[unsafe(method(recordingOutput:didFailWithError:))]
        fn failed(&self, _: &SCRecordingOutput, _: &NSError) {
            let _ = self.ivars().send(NativeEvent::OutputFailed);
        }

        #[unsafe(method(recordingOutputDidFinishRecording:))]
        fn finished(&self, _: &SCRecordingOutput) {
            let _ = self.ivars().send(NativeEvent::Finished);
        }
    }

    // SAFETY: This delegate does not access actor-confined state.
    unsafe impl SCStreamDelegate for Delegate {
        #[unsafe(method(stream:didStopWithError:))]
        fn stopped(&self, _: &SCStream, _: &NSError) {
            let _ = self.ivars().send(NativeEvent::StreamFailed);
        }
    }
);

struct RecordingInput {
    send: Sender<NativeEvent>,
    events: Receiver<NativeEvent>,
    cancellation: Cancellation,
}

impl RecordingInput {
    fn check_active(&self) -> Result<(), Error> {
        if self.cancellation.is_cancelled() {
            Err(Error::Cancelled)
        } else {
            Ok(())
        }
    }
}

fn record(
    target: RecordingTarget,
    settings: &RecordingSettings,
    directory: &Path,
    sharing: WindowSharing,
    events: &Sender<Event>,
    input: &RecordingInput,
) -> Result<Clip, Error> {
    input.check_active()?;
    fs::create_dir_all(directory).map_err(|_| Error::Save)?;
    if free_bytes(directory).is_some_and(|free| free < MINIMUM_START) {
        return Err(Error::Disk);
    }
    if settings.microphone {
        microphone(input)?;
    }
    input.check_active()?;
    let (filter, configuration) = configuration(target, settings, sharing)?;
    input.check_active()?;
    let native = &input.events;
    // SAFETY: Both delegates are held until after the stream has been stopped and the output has
    // finished. All objects passed to the framework are live and configuration is done once.
    let (stream, path) = unsafe {
        let delegate: Retained<Delegate> =
            objc2::msg_send![super(Delegate::alloc().set_ivars(input.send.clone())), init];
        let output_configuration = SCRecordingOutputConfiguration::new();
        let types = output_configuration.availableOutputFileTypes();
        let (file_type, extension) = if let Some(mov) =
            AVFileTypeQuickTimeMovie.filter(|value| types.containsObject(value))
        {
            (mov, "mov")
        } else {
            (
                AVFileTypeMPEG4
                    .filter(|value| types.containsObject(value))
                    .ok_or(Error::Capture)?,
                "mp4",
            )
        };
        let path = directory.join(format!(
            "pending-{}-{}@{}.{}",
            std::process::id(),
            Uuid::new_v4(),
            chrono::Local::now().format(RECORDING_NAME_FORMAT),
            extension
        ));
        let url = file_url(&path, false).ok_or(Error::Save)?;
        output_configuration.setOutputURL(&url);
        output_configuration.setOutputFileType(file_type);
        if settings.codec == Codec::Hevc
            && let Some(hevc) = AVVideoCodecTypeHEVC
            && output_configuration
                .availableVideoCodecTypes()
                .containsObject(hevc)
        {
            output_configuration.setVideoCodecType(hevc);
        } else {
            output_configuration.setVideoCodecType(AVVideoCodecTypeH264.ok_or(Error::Capture)?);
        }
        let output = SCRecordingOutput::initWithConfiguration_delegate(
            SCRecordingOutput::alloc(),
            &output_configuration,
            ProtocolObject::from_ref(&*delegate),
        );
        let stream = SCStream::initWithFilter_configuration_delegate(
            SCStream::alloc(),
            &filter,
            &configuration,
            Some(ProtocolObject::from_ref(&*delegate)),
        );
        stream
            .addRecordingOutput_error(&output)
            .map_err(|_| Error::Capture)?;
        ((stream, output, delegate), path)
    };
    input.check_active()?;
    let process = NSProcessInfo::processInfo();
    let activity = process.beginActivityWithOptions_reason(
        NSActivityOptions::IdleSystemSleepDisabled,
        ns_string!("Screen recording"),
    );
    let send = input.send.clone();
    let started = RcBlock::new(move |error: *mut NSError| {
        if !error.is_null() {
            let _ = send.send(NativeEvent::StreamFailed);
        }
    });
    // SAFETY: ScreenCaptureKit copies the callback, which only sends a worker event.
    unsafe { stream.0.startCaptureWithCompletionHandler(Some(&started)) };
    let mut finalized = None;
    let mut stop_reason = StopReason::Completed;
    let capture = (|| {
        match native.recv_timeout(NATIVE_TIMEOUT) {
            Ok(NativeEvent::Started) => {}
            Ok(NativeEvent::Stop) => return Err(Error::Cancelled),
            Ok(NativeEvent::Finished) => {
                finalized = Some(Output::Finished);
                return Ok(());
            }
            Ok(NativeEvent::OutputFailed) => {
                finalized = Some(Output::Failed);
                return Err(Error::Capture);
            }
            _ => return Err(Error::Capture),
        }
        let _ = events.send(Event::Started);
        let mut disk_check = Instant::now() + Duration::from_secs(1);
        loop {
            match native.recv_timeout(disk_check.saturating_duration_since(Instant::now())) {
                Ok(NativeEvent::Finished) => {
                    finalized = Some(Output::Finished);
                    break;
                }
                Ok(NativeEvent::OutputFailed) => {
                    finalized = Some(Output::Failed);
                    break;
                }
                Ok(NativeEvent::Stop | NativeEvent::StreamFailed)
                | Err(mpsc::RecvTimeoutError::Disconnected) => break,
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    if let Some(reason) = disk_stop(free_bytes(directory)) {
                        stop_reason = reason;
                        break;
                    }
                    disk_check = Instant::now() + Duration::from_secs(1);
                }
                _ => {}
            }
        }
        Ok(())
    })();
    let stopped = stop_stream(&stream.0);
    let finalized = finalized.unwrap_or_else(|| {
        if capture.is_ok() {
            wait_for_output(native, NATIVE_TIMEOUT)
        } else {
            Output::Unconfirmed
        }
    });
    drop(stream);
    // SAFETY: This token came from beginActivity on the same NSProcessInfo instance.
    unsafe { process.endActivity(&activity) };
    let result = if finalized == Output::Finished {
        load_clip(&path, stop_reason)
    } else {
        Err(capture
            .err()
            .or_else(|| stopped.err())
            .unwrap_or(Error::Capture))
    };
    if result.is_err()
        && finalized != Output::Unconfirmed
        && fs::metadata(&path).is_ok_and(|metadata| metadata.len() == 0)
    {
        let _ = fs::remove_file(&path);
    }
    result
}

fn stop_stream(stream: &SCStream) -> Result<(), Error> {
    let (sender, receiver) = mpsc::channel();
    let handler = RcBlock::new(move |error: *mut NSError| {
        let _ = sender.send(error.is_null());
    });
    // SAFETY: ScreenCaptureKit copies the block, which only sends a bool to this worker.
    unsafe { stream.stopCaptureWithCompletionHandler(Some(&handler)) };
    receiver
        .recv_timeout(NATIVE_TIMEOUT)
        .ok()
        .filter(|success| *success)
        .map(|_| ())
        .ok_or(Error::Capture)
}

fn configuration(
    target: RecordingTarget,
    settings: &RecordingSettings,
    sharing: WindowSharing,
) -> Result<(Retained<SCContentFilter>, Retained<SCStreamConfiguration>), Error> {
    let content = screen::shareable().map_err(|_| Error::Unavailable)?;
    let config;
    let filter;
    // SAFETY: The snapshot and the derived filter stay live. The source rectangle was clipped
    // to the chosen display and all options are supported by the recording output's minimum OS.
    unsafe {
        config = SCStreamConfiguration::new();
        let mut size = None;
        match target {
            RecordingTarget::Window(id) => {
                let window = content
                    .windows()
                    .iter()
                    .find(|window| window.windowID() == id)
                    .ok_or(Error::Unavailable)?;
                filter = SCContentFilter::initWithDesktopIndependentWindow(
                    SCContentFilter::alloc(),
                    &window,
                );
                config.setScalesToFit(true);
            }
            RecordingTarget::Area(id, _) | RecordingTarget::Screen(id) => {
                let display = content
                    .displays()
                    .iter()
                    .find(|display| display.displayID() == id)
                    .ok_or(Error::Unavailable)?;
                let exclusions = screen::front_to_back()
                    .into_iter()
                    .filter(|entry| {
                        entry.owner == std::process::id()
                            && (sharing == WindowSharing::Hide || !entry.shared)
                    })
                    .map(|entry| entry.window.id)
                    .collect::<std::collections::HashSet<_>>();
                let windows = content
                    .windows()
                    .iter()
                    .filter(|window| exclusions.contains(&window.windowID()))
                    .collect::<Vec<_>>();
                filter = SCContentFilter::initWithDisplay_excludingWindows(
                    SCContentFilter::alloc(),
                    &display,
                    &NSArray::from_retained_slice(&windows),
                );
                if let RecordingTarget::Area(_, area) = target {
                    let frame = display.frame();
                    size = Some(CGSize::new(area.width, area.height));
                    config.setSourceRect(CGRect::new(
                        CGPoint::new(area.x - frame.origin.x, area.y - frame.origin.y),
                        size.ok_or(Error::Unavailable)?,
                    ));
                }
            }
        }
        let size = size.unwrap_or_else(|| filter.contentRect().size);
        let (width, height) =
            recording_size(size.width, size.height, f64::from(filter.pointPixelScale()))
                .ok_or(Error::Unavailable)?;
        config.setWidth(width);
        config.setHeight(height);
        config.setMinimumFrameInterval(CMTime::new(1, 60));
        config.setShowsCursor(true);
        config.setCaptureResolution(SCCaptureResolutionType::Best);
        config.setIgnoreShadowsDisplay(true);
        config.setIgnoreShadowsSingleWindow(true);
        config.setShouldBeOpaque(true);
        config.setCapturesAudio(settings.system_audio);
        config.setExcludesCurrentProcessAudio(true);
        config.setSampleRate(48_000);
        config.setChannelCount(2);
        config.setCaptureMicrophone(settings.microphone);
    }
    Ok((filter, config))
}

fn microphone(input: &RecordingInput) -> Result<(), Error> {
    let sender = input.send.clone();
    let callback = RcBlock::new(move |granted: objc2::runtime::Bool| {
        let _ = sender.send(NativeEvent::MicrophoneAccess(granted.as_bool()));
    });
    // SAFETY: The media type is a framework string constant and the callback only owns a sender.
    let audio = unsafe { AVMediaTypeAudio }.ok_or(Error::NoMicrophone)?;
    let granted = unsafe {
        match AVCaptureDevice::authorizationStatusForMediaType(audio) {
            AVAuthorizationStatus::Authorized => true,
            AVAuthorizationStatus::NotDetermined => {
                AVCaptureDevice::requestAccessForMediaType_completionHandler(audio, &callback);
                wait_for_microphone(&input.events).ok_or(Error::Cancelled)?
            }
            _ => false,
        }
    };
    input.check_active()?;
    if !granted {
        return Err(Error::Microphone);
    }
    // SAFETY: The media type is a framework constant.
    unsafe { AVCaptureDevice::defaultDeviceWithMediaType(audio) }
        .map(|_| ())
        .ok_or(Error::NoMicrophone)
}

fn free_bytes(directory: &Path) -> Option<u64> {
    use std::os::unix::ffi::OsStrExt;
    let path = std::ffi::CString::new(directory.as_os_str().as_bytes()).ok()?;
    let mut disk = std::mem::MaybeUninit::<libc::statvfs>::uninit();
    // SAFETY: The directory is a C string and statvfs sets the entire struct on success.
    if unsafe { libc::statvfs(path.as_ptr(), disk.as_mut_ptr()) } != 0 {
        return None;
    }
    // SAFETY: statvfs successfully initialized the result.
    let disk = unsafe { disk.assume_init() };
    Some(u64::from(disk.f_bavail).saturating_mul(disk.f_frsize))
}

fn asset(path: &Path) -> Result<Retained<AVURLAsset>, Error> {
    let url = file_url(path, false).ok_or(Error::Save)?;
    // SAFETY: The file URL is live and no optional asset settings are supplied.
    Ok(unsafe { AVURLAsset::URLAssetWithURL_options(&url, None) })
}

fn clip_trim(asset: &AVURLAsset) -> Result<Trim, Error> {
    // SAFETY: The asset is a finished local file, read synchronously on a worker.
    #[allow(deprecated)]
    let trim = Trim::new(unsafe { asset.duration().seconds() });
    (trim.duration() > 0.).then_some(trim).ok_or(Error::Empty)
}

fn load_clip(path: &Path, stop_reason: StopReason) -> Result<Clip, Error> {
    let asset = asset(path)?;
    Ok(Clip {
        path: path.to_owned(),
        trim: clip_trim(&asset)?,
        stop_reason,
    })
}

/// Decode the review's filmstrip off the main thread while it remains open.
pub fn filmstrip(path: &Path, trim: Trim, cancellation: &Cancellation) -> Vec<Image> {
    if cancellation.is_cancelled() {
        return Vec::new();
    }
    let Ok(asset) = asset(path) else {
        return Vec::new();
    };
    // SAFETY: The asset is a finished local file. Frames are read on the worker and each image
    // is converted while retained by the worker.
    #[allow(deprecated)]
    unsafe {
        let generator =
            AVAssetImageGenerator::initWithAsset(AVAssetImageGenerator::alloc(), &asset);
        generator.setAppliesPreferredTrackTransform(true);
        generator.setMaximumSize(CGSize::new(240., 240.));
        let tolerance = CMTime::with_seconds(0.5, 600);
        generator.setRequestedTimeToleranceBefore(tolerance);
        generator.setRequestedTimeToleranceAfter(tolerance);
        decode_filmstrip(
            trim.frames(8),
            || !cancellation.is_cancelled(),
            |time| {
                let time = CMTime::with_seconds(time, 600);
                let image = generator
                    .copyCGImageAtTime_actualTime_error(time, std::ptr::null_mut())
                    .ok()?;
                screen::rgba_image(&image, 1.).ok()
            },
        )
    }
}

/// Default save directory returned by Foundation.
pub fn desktop() -> Option<PathBuf> {
    NSFileManager::defaultManager()
        .URLsForDirectory_inDomains(
            NSSearchPathDirectory::DesktopDirectory,
            NSSearchPathDomainMask::UserDomainMask,
        )
        .firstObject()
        .as_deref()
        .and_then(file_path)
}

/// Save a recording as a unique file, leaving the original available until export succeeds.
pub fn export(
    source: &Path,
    trim: Trim,
    folder: &Path,
    container: Container,
) -> Result<PathBuf, Error> {
    let staging = staging_folder(folder).map_err(|_| Error::Save)?;
    let stage = staging
        .path()
        .join(format!("recording.{}", container.extension()));
    if trim.is_whole()
        && source
            .extension()
            .is_some_and(|ext| ext == container.extension())
    {
        stage_whole_recording(source, &stage).map_err(|_| Error::Save)?;
    } else {
        encode(source, trim, &stage, container)?;
    }
    let stem = recording_export_stem(source, || {
        fs::metadata(source)
            .and_then(|metadata| metadata.created().or_else(|_| metadata.modified()))
            .map_or_else(
                |_| chrono::Local::now(),
                chrono::DateTime::<chrono::Local>::from,
            )
            .format(RECORDING_NAME_FORMAT)
            .to_string()
    });
    persist_export(stage, folder, &stem, container.extension()).map_err(|_| Error::Save)
}

/// Stage a self-contained clipboard export in the system temporary directory.
pub fn export_to_clipboard(
    source: &Path,
    trim: Trim,
    container: Container,
) -> Result<(PathBuf, tempfile::TempDir), Error> {
    let folder = clipboard_folder(&std::env::temp_dir()).map_err(|_| Error::Save)?;
    let path = export(source, trim, folder.path(), container)?;
    Ok((path, folder))
}

fn encode(source: &Path, trim: Trim, stage: &Path, container: Container) -> Result<(), Error> {
    let asset = asset(source)?;
    let url = file_url(stage, false).ok_or(Error::Save)?;
    // SAFETY: AVFoundation owns all preset and file type constants for the life of the process.
    let file_type: &AVFileType = unsafe {
        match container {
            Container::Mov => AVFileTypeQuickTimeMovie,
            Container::Mp4 => AVFileTypeMPEG4,
        }
    }
    .ok_or(Error::Save)?;
    // SAFETY: Both presets are immutable framework strings.
    for preset in unsafe {
        [
            AVAssetExportPresetPassthrough,
            AVAssetExportPresetHighestQuality,
        ]
    } {
        if encode_with_preset(&asset, trim, &url, file_type, preset).is_ok() {
            return Ok(());
        }
        let _ = fs::remove_file(stage);
    }
    Err(Error::Save)
}

#[allow(deprecated)]
fn encode_with_preset(
    asset: &AVURLAsset,
    trim: Trim,
    url: &NSURL,
    file_type: &AVFileType,
    preset: &objc2_foundation::NSString,
) -> Result<(), Error> {
    let (sent, received) = mpsc::channel();
    let completed = RcBlock::new(move || {
        let _ = sent.send(());
    });
    // SAFETY: The asset, types and target URL stay valid throughout export. AVFoundation copies
    // the completion block. No caller reads the staging file until export completes.
    unsafe {
        let session = AVAssetExportSession::initWithAsset_presetName(
            AVAssetExportSession::alloc(),
            asset,
            preset,
        )
        .ok_or(Error::Save)?;
        if !session.supportedFileTypes().containsObject(file_type) {
            return Err(Error::Save);
        }
        session.setOutputURL(Some(url));
        session.setOutputFileType(Some(file_type));
        if !trim.is_whole() {
            session.setTimeRange(CMTimeRange::from_time_to_time(
                CMTime::with_seconds(trim.start(), 600),
                CMTime::with_seconds(trim.end(), 600),
            ));
        }
        session.exportAsynchronouslyWithCompletionHandler(&completed);
        received.recv().map_err(|_| Error::Save)?;
        (session.status() == AVAssetExportSessionStatus::Completed)
            .then_some(())
            .ok_or(Error::Save)
    }
}

/// Copy a file reference so apps can paste the exported recording.
pub fn copy_file(path: &Path) -> Result<(), Error> {
    MainThreadMarker::new().ok_or(Error::Clipboard)?;
    let url = file_url(path, false).ok_or(Error::Clipboard)?;
    let pasteboard = NSPasteboard::generalPasteboard();
    pasteboard.clearContents();
    pasteboard
        .writeObjects(&NSArray::from_slice(&[ProtocolObject::from_ref(&*url)]))
        .then_some(())
        .ok_or(Error::Clipboard)
}

/// Recover finished recordings left by exited processes and return the last published file.
pub fn recover(directory: &Path, folder: &Path) -> Option<PathBuf> {
    recover_pending_recordings(directory, |path| {
        if !is_pending_recording(path) {
            return None;
        }
        let source = fs::File::open(path).ok()?;
        // Hold the claim until export and removal finish, so two launches never rescue one clip.
        source.try_lock().ok()?;
        let asset = asset(path).ok()?;
        let trim = clip_trim(&asset).ok()?;
        let recovered = export(path, trim, folder, Container::Mov).ok()?;
        let _ = fs::remove_file(path);
        Some(recovered)
    })
}

fn is_pending_recording(path: &Path) -> bool {
    if !path
        .extension()
        .is_some_and(|ext| ext == "mov" || ext == "mp4")
    {
        return false;
    }
    let Some((pid, id)) = path
        .file_stem()
        .and_then(|name| name.to_str())
        .and_then(|name| name.strip_prefix("pending-"))
        .and_then(|name| name.split_once('-'))
    else {
        return false;
    };
    let id = id.split_once('@').map_or(id, |(id, _)| id);
    let Ok(pid) = pid.parse::<libc::pid_t>() else {
        return false;
    };
    if pid <= 0 || Uuid::parse_str(id).is_err() {
        return false;
    }
    // SAFETY: pid is positive, and signal zero only checks whether that process exists.
    let status = unsafe { libc::kill(pid, 0) };
    status == -1 && io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recovery_skips_a_pending_file_until_its_owner_exits() {
        let mut child = std::process::Command::new("/bin/sleep")
            .arg("30")
            .spawn()
            .unwrap();
        let file = PathBuf::from(format!("pending-{}-{}.mov", child.id(), Uuid::new_v4()));
        let named = PathBuf::from(format!(
            "pending-{}-{}@Screen Recording 2026-01-02 at 03.04.05.mov",
            child.id(),
            Uuid::new_v4()
        ));
        let active = [is_pending_recording(&file), is_pending_recording(&named)];
        let _ = child.kill();
        child.wait().unwrap();

        assert_eq!(active, [false, false]);
        assert!(is_pending_recording(&file));
        assert!(is_pending_recording(&named));
    }

    #[test]
    fn export_preserves_an_existing_file_and_the_unedited_source() {
        let folder = tempfile::tempdir().unwrap();
        let original = folder.path().join("original.mov");
        fs::write(&original, b"unedited").unwrap();
        let occupied = folder.path().join("Recording.mov");
        fs::write(&occupied, b"existing").unwrap();
        let stage = folder.path().join("stage.mov");
        fs::copy(&original, &stage).unwrap();
        let path = persist_export(stage, folder.path(), "Recording", "mov").unwrap();

        assert_eq!(path, folder.path().join("Recording (1).mov"));
        assert_eq!(fs::read(path).unwrap(), b"unedited");
        assert_eq!(fs::read(original).unwrap(), b"unedited");
        assert_eq!(fs::read(occupied).unwrap(), b"existing");
    }
}

/// The native playback surface layered over the trimmer's video rectangle.
pub struct Player {
    view: Retained<objc2_av_kit::AVPlayerView>,
    player: Retained<objc2_av_foundation::AVPlayer>,
}

impl Player {
    /// Attach local movie playback to a capture panel, at its top edge.
    pub fn attach(panel: &crate::Panel, path: &Path, size: (f64, f64)) -> Option<Self> {
        use objc2_av_foundation::AVPlayer;
        use objc2_av_kit::{AVPlayerView, AVPlayerViewControlsStyle};
        let main = MainThreadMarker::new()?;
        let url = file_url(path, false)?;
        let content = panel.window.contentView()?;
        let y = content.bounds().size.height - size.1;
        let frame = CGRect::new(CGPoint::new(0., y), CGSize::new(size.0, size.1));
        // SAFETY: AppKit and AVKit views are created on the main thread. The panel retains its
        // subview and the player reads a kept local recording.
        let (view, player) = unsafe {
            let player = AVPlayer::playerWithURL(&url, main);
            let view = AVPlayerView::initWithFrame(main.alloc(), frame);
            view.setPlayer(Some(&player));
            view.setControlsStyle(AVPlayerViewControlsStyle::Floating);
            (view, player)
        };
        content.addSubview(&view);
        Some(Self { view, player })
    }

    /// Show the trim boundary and limit forward playback to the kept end.
    pub fn seek(&self, trim: Trim, time: f64) {
        // SAFETY: The player and item are retained on the main thread.
        unsafe {
            self.player.pause();
            if let Some(item) = self.player.currentItem() {
                item.setForwardPlaybackEndTime(CMTime::with_seconds(trim.end(), 600));
            }
            self.player.seekToTime(CMTime::with_seconds(time, 600));
        }
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        // SAFETY: The view makes Player main-thread-only.
        unsafe { self.player.pause() };
        self.view.removeFromSuperview();
    }
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = objc2::MainThreadOnly]
    #[ivars = std::cell::Cell<bool>]
    struct StopMenuTarget;

    impl StopMenuTarget {
        #[unsafe(method(stopRecording:))]
        fn stop_recording(&self, _: &objc2_app_kit::NSMenuItem) {
            self.ivars().set(true);
        }
    }
);

/// Open the recording indicator's contextual menu and report whether Stop was chosen.
pub fn stop_menu() -> bool {
    use objc2::sel;
    use objc2_app_kit::{NSEvent, NSMenu, NSMenuItem};
    let Some(main) = MainThreadMarker::new() else {
        return false;
    };
    let menu = NSMenu::new(main);
    // SAFETY: The target implements the selector. The menu runs synchronously while both live.
    let target: Retained<StopMenuTarget> = unsafe {
        let target: Retained<StopMenuTarget> = objc2::msg_send![
            super(
                main.alloc::<StopMenuTarget>()
                    .set_ivars(std::cell::Cell::new(false))
            ),
            init
        ];
        let stop = NSMenuItem::initWithTitle_action_keyEquivalent(
            main.alloc(),
            ns_string!("Stop Recording"),
            Some(sel!(stopRecording:)),
            ns_string!(""),
        );
        stop.setTarget(Some(&target));
        menu.addItem(&stop);
        target
    };
    menu.popUpMenuPositioningItem_atLocation_inView(None, NSEvent::mouseLocation(), None);
    target.ivars().get()
}
