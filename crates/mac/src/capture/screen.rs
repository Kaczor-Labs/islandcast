// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Vorssaint
// Ported from Vorssaint Utils, Sources/Vorssaint/Services/QuickTools/ScreenshotCaptureEngine.swift
// (89d2626 and 1dca3339).

use std::collections::HashMap;
use std::ptr::NonNull;
use std::sync::mpsc;

use block2::RcBlock;
use islandcast_core::Rect;
use islandcast_core::capture::{
    Cancellation, DisplayStill, Error, Image, Point, Window, WindowSharing, WindowStills,
    composited_window, covering_display, same_window_frame,
};
use objc2::rc::{Retained, autoreleasepool};
use objc2::{AnyThread, ClassType, MainThreadMarker, sel};
use objc2_core_foundation::{
    CFDictionary, CFNumber, CFRetained, CFString, CFType, CGPoint, CGRect, CGSize,
};
use objc2_core_graphics::{
    CGBitmapContextCreate, CGBitmapContextGetData, CGColorSpace, CGContext, CGEvent, CGImage,
    CGImageAlphaInfo, CGMainDisplayID, CGPreflightScreenCaptureAccess,
    CGRequestScreenCaptureAccess, CGWindowListCopyWindowInfo, CGWindowListOption,
    kCGColorSpaceSRGB, kCGWindowAlpha, kCGWindowBounds, kCGWindowLayer, kCGWindowNumber,
    kCGWindowOwnerPID, kCGWindowSharingState,
};
use objc2_foundation::{NSArray, NSError};
use objc2_screen_capture_kit::{
    SCCaptureResolutionType, SCContentFilter, SCDisplay, SCScreenshotConfiguration,
    SCScreenshotDynamicRange, SCScreenshotManager, SCScreenshotOutput, SCShareableContent,
    SCStreamConfiguration, SCWindow,
};

pub(super) enum Target {
    Pointer(Point),
    All,
}

/// Read the mouse position in the window server's global screen points.
pub fn pointer() -> Option<Point> {
    let event = CGEvent::new(None)?;
    let point = CGEvent::location(Some(&event));
    Some(Point {
        x: point.x,
        y: point.y,
    })
}

/// Check for screen capture permission without requesting it.
pub fn screen_access() -> bool {
    CGPreflightScreenCaptureAccess()
}

/// Request the screen capture grant on the main thread in response to a capture command.
pub fn request_screen_access() -> bool {
    screen_access() || (MainThreadMarker::new().is_some() && CGRequestScreenCaptureAccess())
}

pub(super) fn capture(
    sharing: WindowSharing,
    private_windows: &[u32],
    target: Target,
    cancellation: &Cancellation,
) -> Result<(Vec<DisplayStill>, Vec<WindowStills>), Error> {
    // Completion handlers need the system's queues to remain free; never wait on AppKit's thread.
    if MainThreadMarker::new().is_some() {
        return Err(Error::Capture);
    }
    if !screen_access() {
        return Err(Error::Permission);
    }
    autoreleasepool(|_| capture_inner(sharing, private_windows, target, cancellation))
}

fn capture_inner(
    sharing: WindowSharing,
    private_windows: &[u32],
    target: Target,
    cancellation: &Cancellation,
) -> Result<(Vec<DisplayStill>, Vec<WindowStills>), Error> {
    check_active(cancellation)?;
    let windows = front_to_back();
    let index: HashMap<_, _> = windows.iter().map(|item| (item.window.id, item)).collect();
    let content = shareable()?;

    // SAFETY: Shareable content is an immutable snapshot, with ScreenCaptureKit-owned windows.
    let (displays, sources) = unsafe { (content.displays(), content.windows()) };
    let excluded_sources: Vec<_> = sources
        .iter()
        .filter(|window| {
            // SAFETY: A window in the shareable snapshot provides an immutable ID and owner.
            let (id, owner) = unsafe {
                (
                    window.windowID(),
                    window
                        .owningApplication()
                        .and_then(|owner| u32::try_from(owner.processID()).ok()),
                )
            };
            let listed = index.get(&id);
            let own = owner == Some(std::process::id())
                || listed.is_some_and(|item| item.owner == std::process::id());
            let hidden = sharing == WindowSharing::Hide || listed.is_some_and(|item| !item.shared);
            private_windows.contains(&id) || (own && hidden)
        })
        .collect();
    let excluded_sources = NSArray::from_retained_slice(&excluded_sources);

    let mut displays: Vec<_> = displays.iter().collect();
    // SAFETY: The immutable SCDisplay identifiers may be read on this worker.
    displays.sort_by_key(|display| unsafe { display.displayID() != CGMainDisplayID() });
    let display_frames: Vec<_> = displays
        .iter()
        .map(|display| {
            // SAFETY: These properties are read-only on the retained display snapshot.
            unsafe { (display.displayID(), rect(display.frame())) }
        })
        .collect();

    let mut frozen = Vec::new();
    if let Target::Pointer(point) = target {
        check_active(cancellation)?;
        let chosen = display_frames
            .iter()
            .position(|(_, frame)| {
                point.x >= frame.x
                    && point.x < frame.x + frame.width
                    && point.y >= frame.y
                    && point.y < frame.y + frame.height
            })
            .ok_or(Error::Unavailable)?;
        let display = displays.get(chosen).ok_or(Error::Unavailable)?;
        frozen.push(display_shot(
            display,
            &excluded_sources,
            DisplayMode::Exclude,
        )?);
        return Ok((frozen, Vec::new()));
    }
    for display in &displays {
        check_active(cancellation)?;
        frozen.push(display_shot(
            display,
            &excluded_sources,
            DisplayMode::Exclude,
        )?);
    }
    if frozen.is_empty() {
        return Err(Error::Unavailable);
    }

    check_active(cancellation)?;
    let windows = front_to_back();
    let current = shareable()?;
    // SAFETY: The retained shareable content is an immutable snapshot.
    let current = unsafe { current.windows() };
    let sources: HashMap<_, _> = current
        .iter()
        .map(|window| {
            // SAFETY: The retained window reference exposes a read-only ID.
            (unsafe { window.windowID() }, window)
        })
        .collect();
    let mut stills = Vec::new();
    for item in windows.iter().filter(|item| item.window.eligible()) {
        check_active(cancellation)?;
        let window = item.window;
        if private_windows.contains(&window.id)
            || (item.owner == std::process::id()
                && (sharing == WindowSharing::Hide || !item.shared))
        {
            continue;
        }
        let source = sources.get(&window.id);
        // SAFETY: The retained window is from the snapshot taken immediately after the displays.
        let before = source.map(|source| rect(unsafe { source.frame() }));
        let mut still = WindowStills {
            window,
            before,
            after: None,
            composite: None,
            isolated: None,
        };
        if let (Some(source), Some(before)) = (source, before) {
            if same_window_frame(before, window.frame)
                && let Some(id) = covering_display(window.frame, &display_frames)
                && let Some(position) = display_frames
                    .iter()
                    .position(|(display, _)| *display == id)
            {
                let windows = NSArray::from_slice(&[&**source]);
                still.composite = display_shot(&displays[position], &windows, DisplayMode::Include)
                    .ok()
                    .and_then(|display| composited_window(&display, window.frame));
            }
            if still.composite.is_none() {
                check_active(cancellation)?;
                still.isolated = isolated_shot(source, before).ok();
            }
        }
        stills.push(still);
    }
    let after: HashMap<_, _> = front_to_back()
        .into_iter()
        .map(|item| (item.window.id, item.window.frame))
        .collect();
    for still in stills.iter_mut().filter(|still| still.composite.is_some()) {
        check_active(cancellation)?;
        still.after = after.get(&still.window.id).copied();
        if !still
            .after
            .is_some_and(|frame| same_window_frame(frame, still.window.frame))
            && let Some(source) = sources.get(&still.window.id)
            && let Some(before) = still.before
        {
            still.isolated = isolated_shot(source, before).ok();
        }
    }
    Ok((frozen, stills))
}

fn check_active(cancellation: &Cancellation) -> Result<(), Error> {
    if cancellation.is_cancelled() {
        Err(Error::Inactive)
    } else {
        Ok(())
    }
}

pub(super) fn shareable() -> Result<Retained<SCShareableContent>, Error> {
    // Only immutable ScreenCaptureKit snapshot objects cross from the completion callback.
    struct Snapshot(Retained<SCShareableContent>);
    // SAFETY: The OS snapshot has no mutable API and does not have thread affinity. The receiver
    // becomes the only Rust owner and only reads the snapshot through ScreenCaptureKit's getters.
    unsafe impl Send for Snapshot {}

    let (sender, receiver) = mpsc::channel();
    let completion = RcBlock::new(move |value: *mut SCShareableContent, _: *mut NSError| {
        // SAFETY: ScreenCaptureKit supplies a borrowed live snapshot or nil during this callback.
        let value = unsafe { Retained::retain(value) }
            .map(Snapshot)
            .ok_or(Error::Capture);
        let _ = sender.send(value);
    });
    // SAFETY: The block owns the sender, and may be copied and invoked on a system queue.
    unsafe {
        SCShareableContent::getShareableContentExcludingDesktopWindows_onScreenWindowsOnly_completionHandler(
        false, true, &completion,
    )
    };
    drop(completion);
    receiver
        .recv()
        .map_err(|_| Error::Capture)?
        .map(|snapshot| snapshot.0)
}

enum DisplayMode {
    Include,
    Exclude,
}

fn display_shot(
    display: &SCDisplay,
    windows: &NSArray<SCWindow>,
    mode: DisplayMode,
) -> Result<DisplayStill, Error> {
    // SAFETY: Both inputs are live objects from the shareable content snapshot.
    let (id, frame, filter) = unsafe {
        let filter = match mode {
            DisplayMode::Include => SCContentFilter::initWithDisplay_includingWindows(
                SCContentFilter::alloc(),
                display,
                windows,
            ),
            DisplayMode::Exclude => SCContentFilter::initWithDisplay_excludingWindows(
                SCContentFilter::alloc(),
                display,
                windows,
            ),
        };
        (display.displayID(), rect(display.frame()), filter)
    };
    let image = if matches!(mode, DisplayMode::Exclude)
        && SCScreenshotManager::class()
            .class_method(sel!(captureScreenshotWithFilter:configuration:completionHandler:))
            .is_some()
    {
        native_display_shot(&filter, frame.width)?
    } else {
        shot(&filter, frame, ShotKind::Display)?
    };
    Ok(DisplayStill { id, frame, image })
}

fn native_display_shot(filter: &SCContentFilter, width_points: f64) -> Result<Image, Error> {
    if !width_points.is_finite() || width_points <= 0.0 {
        return Err(Error::Unavailable);
    }
    // SAFETY: The caller checked the macOS 26 screenshot selector before entering this route.
    // The configuration is local and requests the native-resolution SDR image.
    let config = unsafe {
        let config = SCScreenshotConfiguration::new();
        config.setShowsCursor(false);
        config.setIgnoreShadows(true);
        config.setDynamicRange(SCScreenshotDynamicRange::SDR);
        config
    };
    let (sender, receiver) = mpsc::channel();
    let completion = RcBlock::new(move |output: *mut SCScreenshotOutput, _: *mut NSError| {
        // SAFETY: ScreenCaptureKit supplies a retained-for-the-call output or nil.
        let result = unsafe { output.as_ref().and_then(|output| output.sdrImage()) }
            .ok_or(Error::Capture)
            .and_then(|image| {
                let scale = CGImage::width(Some(&image)) as f64 / width_points;
                rgba_image(&image, scale)
            });
        let _ = sender.send(result);
    });
    // SAFETY: The selector is available and the configuration and block are valid for this call.
    unsafe {
        SCScreenshotManager::captureScreenshotWithFilter_configuration_completionHandler(
            filter,
            &config,
            Some(&completion),
        );
    }
    drop(completion);
    receiver.recv().map_err(|_| Error::Capture)?
}

fn isolated_shot(window: &SCWindow, frame: Rect) -> Result<Image, Error> {
    // SAFETY: Window is a live ScreenCaptureKit snapshot element.
    let filter = unsafe {
        SCContentFilter::initWithDesktopIndependentWindow(SCContentFilter::alloc(), window)
    };
    shot(&filter, frame, ShotKind::Isolated)
}

enum ShotKind {
    Display,
    Isolated,
}

fn shot(filter: &SCContentFilter, frame: Rect, kind: ShotKind) -> Result<Image, Error> {
    // SAFETY: The filter is freshly constructed from live screen capture objects on this worker.
    let scale = f64::from(unsafe { filter.pointPixelScale() });
    if !scale.is_finite() || scale <= 0.0 || frame.width <= 0.0 || frame.height <= 0.0 {
        return Err(Error::Unavailable);
    }
    // SAFETY: Configuration is local. SDR is the default, including on macOS 14.
    let config = unsafe {
        let config = SCStreamConfiguration::new();
        config.setWidth((frame.width * scale).round().max(1.0) as usize);
        config.setHeight((frame.height * scale).round().max(1.0) as usize);
        config.setShowsCursor(false);
        config.setIgnoreShadowsDisplay(true);
        if matches!(kind, ShotKind::Isolated) {
            config.setCaptureResolution(SCCaptureResolutionType::Best);
            config.setIgnoreShadowsSingleWindow(true);
            config.setIgnoreGlobalClipSingleWindow(true);
        }
        config
    };
    let (sender, receiver) = mpsc::channel();
    let completion = RcBlock::new(move |image: *mut CGImage, _: *mut NSError| {
        let result = NonNull::new(image).ok_or(Error::Capture).and_then(|image| {
            // SAFETY: The image remains valid until this completion callback returns.
            rgba_image(unsafe { image.as_ref() }, scale)
        });
        let _ = sender.send(result);
    });
    // SAFETY: The filter, configuration and copied block remain live throughout this call.
    unsafe {
        SCScreenshotManager::captureImageWithFilter_configuration_completionHandler(
            filter,
            &config,
            Some(&completion),
        )
    };
    drop(completion);
    receiver.recv().map_err(|_| Error::Capture)?
}

pub(super) fn rgba_image(image: &CGImage, scale: f64) -> Result<Image, Error> {
    let width = CGImage::width(Some(image));
    let height = CGImage::height(Some(image));
    let bitmap = Bitmap::new(width, height).ok_or(Error::Capture)?;
    CGContext::draw_image(
        Some(bitmap.context()),
        CGRect::new(CGPoint::ZERO, CGSize::new(width as f64, height as f64)),
        Some(image),
    );
    bitmap.into_image(scale)
}

pub(super) struct Bitmap {
    context: CFRetained<CGContext>,
    width: usize,
    height: usize,
}

impl Bitmap {
    pub(super) fn new(width: usize, height: usize) -> Option<Self> {
        let row = width.checked_mul(4)?;
        row.checked_mul(height)?;
        // SAFETY: sRGB is a framework-owned constant; a null buffer makes the context own its storage.
        let context = unsafe {
            let space = CGColorSpace::with_name(Some(kCGColorSpaceSRGB))?;
            CGBitmapContextCreate(
                std::ptr::null_mut(),
                width,
                height,
                8,
                row,
                Some(&space),
                CGImageAlphaInfo::PremultipliedLast.0,
            )?
        };
        Some(Self {
            context,
            width,
            height,
        })
    }

    pub(super) fn context(&self) -> &CGContext {
        &self.context
    }

    pub(super) fn into_image(self, scale: f64) -> Result<Image, Error> {
        let length = self.width * self.height * 4;
        let pointer = NonNull::new(CGBitmapContextGetData(Some(&self.context)).cast::<u8>())
            .ok_or(Error::Capture)?;
        // SAFETY: Self::new allocates exactly this length, and the context owns its storage.
        let mut bytes = unsafe { std::slice::from_raw_parts(pointer.as_ptr(), length) }.to_vec();
        for pixel in bytes.as_chunks_mut::<4>().0 {
            let alpha = u32::from(pixel[3]);
            if alpha != 0 && alpha != 255 {
                for channel in &mut pixel[..3] {
                    *channel = ((u32::from(*channel) * 255 + alpha / 2) / alpha).min(255) as u8;
                }
            }
        }
        Image::new(
            u32::try_from(self.width).map_err(|_| Error::Capture)?,
            u32::try_from(self.height).map_err(|_| Error::Capture)?,
            scale,
            bytes,
        )
    }
}

pub(super) fn rect(value: CGRect) -> Rect {
    Rect {
        x: value.origin.x,
        y: value.origin.y,
        width: value.size.width,
        height: value.size.height,
    }
}

pub(super) struct ListedWindow {
    pub(super) window: Window,
    pub(super) owner: u32,
    pub(super) shared: bool,
}

pub(super) fn front_to_back() -> Vec<ListedWindow> {
    let Some(windows) = CGWindowListCopyWindowInfo(
        CGWindowListOption::OptionOnScreenOnly | CGWindowListOption::ExcludeDesktopElements,
        0,
    ) else {
        return Vec::new();
    };
    // SAFETY: CGWindowListCopyWindowInfo documents an array of CF dictionaries with string keys.
    let windows = unsafe { windows.cast_unchecked::<CFDictionary<CFString, CFType>>() };
    windows
        .to_vec()
        .into_iter()
        .filter_map(|entry| {
            // SAFETY: CoreGraphics exports the window dictionary keys as immutable CFStrings.
            unsafe {
                let number = |key| entry.get(key)?.downcast::<CFNumber>().ok();
                let id = u32::try_from(number(kCGWindowNumber)?.as_i64()?).ok()?;
                let layer = i32::try_from(number(kCGWindowLayer)?.as_i64()?).ok()?;
                let owner = u32::try_from(number(kCGWindowOwnerPID)?.as_i64()?).ok()?;
                let shared =
                    number(kCGWindowSharingState).and_then(|value| value.as_i64()) != Some(0);
                let alpha = number(kCGWindowAlpha)
                    .and_then(|value| value.as_f64())
                    .unwrap_or(1.0);
                let bounds = entry
                    .get(kCGWindowBounds)?
                    .downcast::<CFDictionary>()
                    .ok()?;
                let frame = rect(read_rect(&bounds)?);
                Some(ListedWindow {
                    window: Window {
                        id,
                        layer,
                        frame,
                        alpha,
                        visible: true,
                    },
                    owner,
                    shared,
                })
            }
        })
        .collect()
}

fn read_rect(bounds: &CFDictionary) -> Option<CGRect> {
    use objc2_core_graphics::CGRectMakeWithDictionaryRepresentation;
    let mut frame = CGRect::ZERO;
    // SAFETY: The dictionary is live and the output points to a writable CGRect.
    let success = unsafe { CGRectMakeWithDictionaryRepresentation(Some(bounds), &raw mut frame) };
    success.then_some(frame)
}
