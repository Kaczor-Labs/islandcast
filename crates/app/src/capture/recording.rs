// Ported from the Swift capture reference, ScreenRecording/Service/ScreenRecordingModule.swift
// (fa0347111a49e004c6fe2ea2f0491eb41c5d1b1b). AGPL-3.0-or-later.

use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui_kit::{AppContext, AsyncApp, Entity};
use islandcast::images;
use islandcast_core::capture::{
    Cancellation, Command, Container, RecordingSettings, RecordingTarget, RecordingTargets,
    Selection, System, Trim,
};
use islandcast_mac::capture::{self as platform, recording as native};
use islandcast_ui::capture::{
    Feedback, Pick, RecordingStatus, Selector, StopRecording, TRIMMER_HEIGHT, TrimAction, Trimmer,
    VIDEO_HEIGHT, VIDEO_WIDTH,
};

use super::{Runtime, Surface, adopt};
use crate::{Island, data_folder, panel_options};

#[derive(Default)]
pub(super) struct State {
    serial: u64,
    phase: Phase,
}

#[derive(Default)]
enum Phase {
    #[default]
    Idle,
    Choosing(Vec<Surface>),
    Running(Active),
    Reviewing(Box<Review>),
    Exporting,
}

struct Active {
    session: native::Recording,
    options: RecordingSettings,
    started: Option<Instant>,
    indicator: Option<(Surface, Entity<RecordingStatus>)>,
    keep_whole: bool,
    stopping: bool,
}

struct Review {
    window: Surface,
    player: Option<native::Player>,
    clip: native::Clip,
    options: RecordingSettings,
    filmstrip: Cancellation,
}

fn work_folder() -> Option<PathBuf> {
    Some(data_folder()?.join("Recordings"))
}

pub(super) fn recover(runtime: &Rc<Runtime>, island: &Rc<Island>, cx: &mut AsyncApp) {
    let Some((work, desktop)) = work_folder().zip(native::desktop()) else {
        return;
    };
    let (runtime, island) = (Rc::downgrade(runtime), Rc::downgrade(island));
    cx.spawn(async move |cx| {
        let recovered = cx
            .background_spawn(async move { native::recover(&work, &desktop) })
            .await;
        if let (Some(runtime), Some(island), Some(path)) =
            (runtime.upgrade(), island.upgrade(), recovered)
        {
            runtime.feedback(&island, Feedback::file("Recording Recovered", path), cx);
        }
    })
    .detach();
}

impl Runtime {
    pub(super) async fn record_command(
        self: &Rc<Self>,
        island: &Rc<Island>,
        command: Command,
        cx: &mut AsyncApp,
    ) {
        let options = self.model.borrow().preferences().recording.clone();
        if !options.enabled {
            self.error(
                island,
                islandcast_core::capture::Error::Off(command),
                command.icon().0,
                cx,
            );
            return;
        }
        let status = {
            let video = self.recording.borrow();
            match &video.phase {
                Phase::Idle => None,
                Phase::Running(active) => Some(active.started.is_some() && !active.stopping),
                _ => Some(false),
            }
        };
        if let Some(stop) = status {
            if stop {
                self.stop_video(cx);
            }
            return;
        }
        if !native::is_supported() {
            self.record_error(island, native::Error::Unsupported, cx);
            return;
        }
        if !self.mac.request_screen_access() {
            self.record_error(island, native::Error::Permission, cx);
            return;
        }
        let serial = {
            let mut video = self.recording.borrow_mut();
            video.serial = video.serial.wrapping_add(1);
            video.phase = Phase::Choosing(Vec::new());
            video.serial
        };
        let targets = cx.background_spawn(async { native::targets() }).await;
        if !self.is_picking(serial) {
            return;
        }
        let targets = match targets {
            Ok(targets) => Rc::new(targets),
            Err(error) => {
                self.recording.borrow_mut().phase = Phase::Idle;
                self.record_error(island, error, cx);
                return;
            }
        };
        if command == Command::RecordScreen {
            let result = targets.screen_at(platform::pointer().unwrap_or_default());
            self.start_video(island, serial, result, options, cx);
        } else {
            self.open_record_picker(island, serial, command, targets, options, cx);
        }
    }

    fn is_picking(&self, serial: u64) -> bool {
        let video = self.recording.borrow();
        serial == video.serial && matches!(video.phase, Phase::Choosing(_))
    }

    fn open_record_picker(
        self: &Rc<Self>,
        island: &Rc<Island>,
        serial: u64,
        command: Command,
        targets: Rc<RecordingTargets>,
        options: RecordingSettings,
        cx: &mut AsyncApp,
    ) {
        let focused = match targets.screen_at(platform::pointer().unwrap_or_default()) {
            Some(RecordingTarget::Screen(id)) => id,
            _ => return,
        };
        let mut surfaces = Vec::new();
        for &(id, frame) in &targets.displays {
            let Some(native_frame) = platform::selection_frame(frame) else {
                break;
            };
            let (runtime, island, targets, options) = (
                self.clone(),
                island.clone(),
                targets.clone(),
                options.clone(),
            );
            let created = cx.update(|cx| {
                let window = cx
                    .open_window(panel_options(frame.width, frame.height), |window, cx| {
                        let view = cx
                            .new(|cx| Selector::recording(targets.clone(), command, id, frame, cx));
                        view.update(cx, |view, cx| view.focus(window, cx));
                        cx.subscribe(&view, move |_, pick: &Pick, cx| {
                            let (runtime, island, targets, options, pick) = (
                                runtime.clone(),
                                island.clone(),
                                targets.clone(),
                                options.clone(),
                                *pick,
                            );
                            cx.spawn(async move |cx| {
                                let target = match pick {
                                    Pick::Selection(Selection::Cancel) => None,
                                    Pick::Selection(Selection::Gesture {
                                        display,
                                        start,
                                        end,
                                    }) => {
                                        let target = if command == Command::RecordWindow {
                                            targets
                                                .window_at(end)
                                                .map(|window| RecordingTarget::Window(window.id))
                                        } else {
                                            targets.area(display, start, end)
                                        };
                                        let Some(target) = target else { return };
                                        Some(target)
                                    }
                                    _ => return,
                                };
                                runtime.start_video(&island, serial, target, options, cx);
                            })
                            .detach();
                        })
                        .detach();
                        view
                    })
                    .ok()?;
                adopt(window.into(), cx)
            });
            let Some(surface) = created else { break };
            surfaces.push((surface, native_frame, id));
        }
        if surfaces.len() != targets.displays.len() {
            for (surface, _, _) in surfaces {
                surface.close(cx);
            }
            self.recording.borrow_mut().phase = Phase::Idle;
            self.record_error(island, native::Error::Unavailable, cx);
            return;
        }
        for (surface, frame, _) in &surfaces {
            surface.panel.place(Some(*frame));
        }
        if let Some((surface, _, _)) = surfaces.iter().find(|(_, _, id)| *id == focused) {
            surface.panel.make_key();
        }
        self.recording.borrow_mut().phase =
            Phase::Choosing(surfaces.into_iter().map(|(surface, ..)| surface).collect());
    }

    fn start_video(
        self: &Rc<Self>,
        island: &Rc<Island>,
        serial: u64,
        target: Option<RecordingTarget>,
        options: RecordingSettings,
        cx: &mut AsyncApp,
    ) {
        if !self.is_picking(serial) {
            return;
        }
        let phase = std::mem::take(&mut self.recording.borrow_mut().phase);
        if let Phase::Choosing(surfaces) = phase {
            for surface in surfaces {
                surface.close(cx);
            }
        }
        let Some(target) = target else { return };
        let Some(folder) = work_folder() else {
            self.record_error(island, native::Error::Save, cx);
            return;
        };
        let sharing = self.model.borrow().preferences().into();
        let session = match native::Recording::start(target, options.clone(), folder, sharing) {
            Ok(session) => session,
            Err(error) => {
                self.record_error(island, error, cx);
                return;
            }
        };
        self.recording.borrow_mut().phase = Phase::Running(Active {
            session,
            options,
            started: None,
            indicator: None,
            keep_whole: false,
            stopping: false,
        });
        let (runtime, island) = (self.clone(), island.clone());
        cx.spawn(async move |cx| {
            while runtime.poll_video(&island, cx) {
                let delay = if runtime.recording.borrow().is_recording() {
                    250
                } else {
                    75
                };
                cx.background_executor()
                    .timer(Duration::from_millis(delay))
                    .await;
            }
        })
        .detach();
    }

    fn poll_video(self: &Rc<Self>, island: &Rc<Island>, cx: &mut AsyncApp) -> bool {
        let event = {
            let state = self.recording.borrow();
            let Phase::Running(active) = &state.phase else {
                return false;
            };
            if let Some((_, indicator)) = &active.indicator
                && let Some(started) = active.started
            {
                let elapsed = started.elapsed().as_secs();
                indicator.update(cx, |indicator, cx| indicator.tick(elapsed, cx));
            }
            active.session.event()
        };
        match event {
            Some(native::Event::Started) => {
                let show = {
                    let mut video = self.recording.borrow_mut();
                    let Phase::Running(active) = &mut video.phase else {
                        return false;
                    };
                    active.started = Some(Instant::now());
                    !active.stopping
                };
                if show {
                    let indicator = self.recording_indicator(cx);
                    if let Phase::Running(active) = &mut self.recording.borrow_mut().phase {
                        active.indicator = indicator;
                    }
                }
            }
            Some(native::Event::Finished(result)) => {
                let phase = std::mem::take(&mut self.recording.borrow_mut().phase);
                let Phase::Running(active) = phase else {
                    return false;
                };
                if let Some((surface, _)) = active.indicator {
                    surface.close(cx);
                }
                match result {
                    Ok(clip) if active.keep_whole => {
                        let trim = clip.trim;
                        self.export_video(island, clip, trim, active.options, Export::Save, cx);
                    }
                    Ok(clip) => self.open_trimmer(island, clip, active.options, cx),
                    Err(native::Error::Cancelled) if active.stopping => {}
                    Err(error) => self.record_error(island, error, cx),
                }
                return false;
            }
            None => {}
        }
        true
    }

    fn recording_indicator(
        self: &Rc<Self>,
        cx: &mut AsyncApp,
    ) -> Option<(Surface, Entity<RecordingStatus>)> {
        let anchor = Island::resting_frame().or_else(platform::editor_screen)?;
        let frame = anchor.grown_from_top(112., 32.);
        let runtime = self.clone();
        let (surface, view) = cx.update(|cx| {
            let mut view_slot = None;
            let window = cx
                .open_window(panel_options(frame.width, frame.height), |_, cx| {
                    let view = cx.new(|_| RecordingStatus::new(images()));
                    cx.subscribe(&view, move |_, action: &StopRecording, cx| {
                        let (runtime, action) = (runtime.clone(), *action);
                        cx.spawn(async move |cx| {
                            if matches!(action, StopRecording::Button) || native::stop_menu() {
                                runtime.stop_video(cx);
                            }
                        })
                        .detach();
                    })
                    .detach();
                    view_slot = Some(view.clone());
                    view
                })
                .ok()?;
            Some((adopt(window.into(), cx)?, view_slot?))
        })?;
        surface.panel.place(Some(frame));
        Some((surface, view))
    }

    fn stop_video(&self, cx: &mut AsyncApp) {
        let indicator = {
            let mut video = self.recording.borrow_mut();
            let Phase::Running(active) = &mut video.phase else {
                return;
            };
            active.stopping = true;
            active.session.stop();
            active.indicator.take()
        };
        if let Some((surface, _)) = indicator {
            surface.close(cx);
        }
    }

    pub(super) fn disable_recording(self: &Rc<Self>, island: &Rc<Island>, cx: &mut AsyncApp) {
        let phase = {
            let mut video = self.recording.borrow_mut();
            match &mut video.phase {
                Phase::Running(active) => {
                    active.keep_whole = true;
                    None
                }
                Phase::Choosing(_) | Phase::Reviewing(_) => Some(std::mem::take(&mut video.phase)),
                _ => return,
            }
        };
        match phase {
            None => self.stop_video(cx),
            Some(Phase::Choosing(surfaces)) => {
                for surface in surfaces {
                    surface.close(cx);
                }
            }
            Some(Phase::Reviewing(review)) => {
                let Review {
                    window,
                    player,
                    clip,
                    options,
                    filmstrip,
                } = *review;
                filmstrip.cancel();
                drop(player);
                window.close(cx);
                let trim = clip.trim;
                self.export_video(island, clip, trim, options, Export::Save, cx);
            }
            _ => {}
        }
    }

    fn open_trimmer(
        self: &Rc<Self>,
        island: &Rc<Island>,
        clip: native::Clip,
        options: RecordingSettings,
        cx: &mut AsyncApp,
    ) {
        let Some(screen) = platform::editor_screen() else {
            let trim = clip.trim;
            self.export_video(island, clip, trim, options, Export::Save, cx);
            return;
        };
        let frame = islandcast_core::Rect {
            x: screen.x + (screen.width - VIDEO_WIDTH) / 2.,
            y: screen.y + (screen.height - TRIMMER_HEIGHT) / 2.,
            width: VIDEO_WIDTH,
            height: TRIMMER_HEIGHT,
        };
        let (runtime, owner) = (self.clone(), island.clone());
        let surface = cx.update(|cx| {
            let mut view_slot = None;
            let window = cx
                .open_window(panel_options(frame.width, frame.height), |window, cx| {
                    let view = cx.new(|cx| Trimmer::new(clip.trim, &[], cx));
                    view.update(cx, |view, cx| view.focus(window, cx));
                    cx.subscribe(&view, move |_, change: &TrimAction, cx| {
                        let (runtime, owner, change) = (runtime.clone(), owner.clone(), *change);
                        cx.spawn(async move |cx| runtime.trim_video(&owner, change, cx))
                            .detach();
                    })
                    .detach();
                    view_slot = Some(view.downgrade());
                    view
                })
                .ok()?;
            Some((adopt(window.into(), cx)?, view_slot?))
        });
        if let Some((window, view)) = surface {
            window.panel.place(Some(frame));
            let player =
                native::Player::attach(&window.panel, &clip.path, (VIDEO_WIDTH, VIDEO_HEIGHT));
            window.panel.make_key();
            let stop_reason = clip.stop_reason;
            let (path, trim) = (clip.path.clone(), clip.trim);
            let filmstrip = Cancellation::default();
            self.recording.borrow_mut().phase = Phase::Reviewing(Box::new(Review {
                window,
                player,
                clip,
                options,
                filmstrip: filmstrip.clone(),
            }));
            cx.spawn(async move |cx| {
                let cancellation = filmstrip.clone();
                let frames = cx
                    .background_spawn(async move { native::filmstrip(&path, trim, &cancellation) })
                    .await;
                if !filmstrip.is_cancelled() {
                    let _ = view.update(cx, |view, cx| view.set_frames(&frames, cx));
                }
            })
            .detach();
            if stop_reason == native::StopReason::LowDiskSpace {
                self.feedback(
                    island,
                    Feedback {
                        failure: true,
                        ..Feedback::message("Recording stopped: disk almost full.", "record.circle")
                    },
                    cx,
                );
            }
        } else {
            let trim = clip.trim;
            self.export_video(island, clip, trim, options, Export::Save, cx);
        }
    }

    fn trim_video(self: &Rc<Self>, island: &Rc<Island>, action: TrimAction, cx: &mut AsyncApp) {
        if let TrimAction::Change(trim, time) = action {
            if let Phase::Reviewing(review) = &self.recording.borrow().phase
                && let Some(player) = &review.player
            {
                player.seek(trim, time);
            }
            return;
        }
        let review = {
            let mut video = self.recording.borrow_mut();
            if !matches!(video.phase, Phase::Reviewing(_)) {
                return;
            }
            std::mem::take(&mut video.phase)
        };
        let Phase::Reviewing(review) = review else {
            return;
        };
        let Review {
            window,
            player,
            clip,
            options,
            filmstrip,
        } = *review;
        filmstrip.cancel();
        drop(player);
        window.close(cx);
        match action {
            TrimAction::Discard => {
                cx.background_spawn(async move {
                    let _ = std::fs::remove_file(clip.path);
                })
                .detach();
            }
            TrimAction::Copy(trim) => {
                self.export_video(island, clip, trim, options, Export::Copy, cx)
            }
            TrimAction::Save(trim) => {
                self.export_video(island, clip, trim, options, Export::Save, cx)
            }
            TrimAction::Change(..) => {}
        }
    }

    fn export_video(
        self: &Rc<Self>,
        island: &Rc<Island>,
        clip: native::Clip,
        trim: Trim,
        options: RecordingSettings,
        output: Export,
        cx: &mut AsyncApp,
    ) {
        self.recording.borrow_mut().phase = Phase::Exporting;
        let mut progress = Feedback::message("Saving Recording…", "record.circle");
        progress.progress = true;
        self.feedback(island, progress, cx);
        let (runtime, island) = (self.clone(), island.clone());
        cx.spawn(async move |cx| {
            let source = clip.path;
            let source_for_worker = source.clone();
            let destination = cx
                .background_spawn(async move {
                    match output {
                        Export::Save => {
                            let folder = options
                                .folder
                                .or_else(native::desktop)
                                .ok_or(native::Error::Save)?;
                            native::export(&source_for_worker, trim, &folder, options.container)
                                .map(|path| (path, None))
                        }
                        Export::Copy => {
                            native::export_to_clipboard(&source_for_worker, trim, options.container)
                                .map(|(path, folder)| (path, Some(folder)))
                        }
                    }
                })
                .await;
            let message = match destination {
                Ok((path, temporary)) => match output {
                    Export::Save => Some((Feedback::file("Recording Saved", path), true)),
                    Export::Copy if native::copy_file(&path).is_ok() => {
                        let _ = temporary.map(tempfile::TempDir::keep);
                        Some((
                            Feedback::message("Recording Copied", "checkmark.circle"),
                            true,
                        ))
                    }
                    Export::Copy => {
                        let (text, kept, durable) = cx
                            .background_spawn(async move {
                                if let Some(saved) = native::desktop()
                                    .and_then(|folder| native::rescue_export(&path, &folder).ok())
                                {
                                    ("Copy failed. Saved to Desktop.", saved, true)
                                } else if let Some(saved) = work_folder()
                                    .and_then(|folder| native::rescue_export(&path, &folder).ok())
                                {
                                    ("Copy failed. Recording kept.", saved, true)
                                } else {
                                    let _ = temporary.map(tempfile::TempDir::keep);
                                    ("Copy failed. Recording kept.", path, false)
                                }
                            })
                            .await;
                        Some((
                            Feedback {
                                failure: true,
                                ..Feedback::file(text, kept)
                            },
                            durable,
                        ))
                    }
                },
                Err(_) => {
                    let source = source.clone();
                    cx.background_spawn(async move {
                        let desktop = native::desktop()?;
                        let path =
                            native::export(&source, clip.trim, &desktop, Container::Mov).ok()?;
                        Some((
                            Feedback {
                                failure: true,
                                ..Feedback::file("Export failed. Original on Desktop.", path)
                            },
                            true,
                        ))
                    })
                    .await
                }
            };
            runtime.recording.borrow_mut().phase = Phase::Idle;
            if let Some((notice, remove_original)) = message {
                if remove_original {
                    cx.background_spawn(async move {
                        let _ = std::fs::remove_file(source);
                    })
                    .detach();
                }
                runtime.feedback(&island, notice, cx);
            } else {
                runtime.record_error(&island, native::Error::Save, cx);
            }
        })
        .detach();
    }

    fn record_error(self: &Rc<Self>, island: &Rc<Island>, error: native::Error, cx: &mut AsyncApp) {
        self.feedback(
            island,
            Feedback {
                failure: true,
                ..Feedback::message(error.to_string(), "record.circle")
            },
            cx,
        );
    }
}

impl State {
    fn is_recording(&self) -> bool {
        matches!(&self.phase, Phase::Running(active) if active.started.is_some() && !active.stopping)
    }

    pub(super) fn private_windows(&self) -> Vec<u32> {
        match &self.phase {
            Phase::Choosing(windows) => windows.iter().map(|surface| surface.id).collect(),
            Phase::Running(active) => active
                .indicator
                .iter()
                .map(|(surface, _)| surface.id)
                .collect(),
            Phase::Reviewing(review) => vec![review.window.id],
            _ => Vec::new(),
        }
    }
}

#[derive(Clone, Copy)]
enum Export {
    Save,
    Copy,
}
