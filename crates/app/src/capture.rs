//! Connects capture preferences, commands and windows to the app.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::{AnyWindowHandle, App, AppContext, AsyncApp, Entity};
use islandcast::images;
use islandcast_core::Rect;
use islandcast_core::capture::editor::Editor;
use islandcast_core::capture::{
    Capture, Command, CommandSettings, Error, Feature, Frozen, Job, Notice, Output, Selection,
    Start, Store, System,
};
use islandcast_core::launcher::palette::Palette;
use islandcast_mac::capture::{self as platform, Mac, SystemText};
use islandcast_mac::{ChordRegistration, KeyCapture, Panel, ShortcutRegistrationError};
use islandcast_ui::capture::{
    Edit, EditorView, Feedback, NoticeAction, NoticeView, Pick, Selector,
};
use islandcast_ui::settings::capture::{Change, Values, chord_from_hotkey};

use crate::{Island, data_folder, panel_options};

mod recording;

struct Surface {
    window: AnyWindowHandle,
    panel: Panel,
    id: u32,
}

impl Surface {
    fn close(self, cx: &mut AsyncApp) {
        self.panel.place(None);
        let _ = self
            .window
            .update(cx, |_, window, _| window.remove_window());
    }
}

pub(crate) struct Runtime {
    model: RefCell<Capture>,
    mac: Arc<Mac>,
    shortcuts: RefCell<Vec<(Command, ChordRegistration)>>,
    recorder: RefCell<Option<KeyCapture>>,
    windows: RefCell<Vec<Surface>>,
    notice: RefCell<Option<Surface>>,
    notice_id: Cell<u64>,
    ocr_progress: Cell<Option<u64>>,
    recording: RefCell<recording::State>,
}

pub(crate) fn setup(island: &Rc<Island>, cx: &mut App) {
    let Some(directory) = data_folder() else {
        return;
    };
    let model = std::fs::create_dir_all(&directory)
        .map_err(Error::Save)
        .and_then(|_| Store::open(&directory).map_err(Error::from))
        .and_then(Capture::new);
    let model = match model {
        Ok(model) => model,
        Err(error) => {
            eprintln!("Capture settings could not open: {error}");
            return;
        }
    };
    let runtime = Rc::new(Runtime {
        model: RefCell::new(model),
        mac: Arc::default(),
        shortcuts: RefCell::default(),
        recorder: RefCell::default(),
        windows: RefCell::default(),
        notice: RefCell::default(),
        notice_id: Cell::default(),
        ocr_progress: Cell::default(),
        recording: RefCell::default(),
    });
    let _ = island.capture_feature.set(runtime.clone());
    {
        let page = island.settings.capture_page.clone();
        let island = Rc::downgrade(island);
        cx.subscribe(&page, move |_, change: &Change, cx| {
            let (island, change) = (island.clone(), change.clone());
            cx.spawn(async move |cx| {
                if let Some(island) = island.upgrade() {
                    let Some(runtime) = island.capture_feature.get() else {
                        return;
                    };
                    runtime.change(&island, change, cx);
                }
            })
            .detach();
        })
        .detach();
    }
    let island = island.clone();
    cx.spawn(async move |cx| {
        // Capture's own copy of the sharing switch is older; an opt-out on either page wins.
        let island_shows = island.view.update(cx, |view, _| {
            view.palette().preferences.island_shows_in_captures
        });
        let capture_shows = runtime.model.borrow().preferences().show_own_windows;
        if island_shows && !capture_shows {
            island.set_captures_shown(false, cx);
        } else {
            runtime.set_sharing(&island, island_shows, cx);
        }
        if runtime.model.borrow().preferences().screenshots {
            runtime.warm(cx);
        }
        runtime.register_all(&island, cx);
        recording::recover(&runtime, &island, cx);
    })
    .detach();
}

pub(crate) fn run(island: &Rc<Island>, id: &str, cx: &mut App) {
    let Some(command) = Command::from_id(id) else {
        return;
    };
    let island = island.clone();
    cx.spawn(async move |cx| {
        if let Some(runtime) = island.capture_feature.get() {
            runtime.run(&island, command, cx).await;
        }
    })
    .detach();
}

impl Runtime {
    pub(crate) fn populate(&self, palette: &mut Palette) {
        let mut entries = Vec::new();
        let mut hotkeys = Vec::new();
        let model = self.model.borrow();
        for command in Command::ALL {
            if let Ok(settings) = model.store().command(command) {
                if let Some(chord) = settings.hotkey.and_then(chord_from_hotkey) {
                    hotkeys.push((command.id().to_owned(), chord.keycaps()));
                }
                palette
                    .aliases
                    .set_alias(settings.alias.as_deref().unwrap_or(""), command.id());
                palette
                    .visibility
                    .set_item_visible(settings.shown, command.id());
                if model.preferences().enabled(command.feature()) && settings.shown {
                    entries.push(command.entry());
                }
            }
        }
        palette
            .index
            .replace_commands(|id| Command::from_id(id).is_some(), entries);
        palette.replace_hotkey_caps(|id| Command::from_id(id).is_some(), hotkeys);
    }

    fn values(&self) -> Values {
        let model = self.model.borrow();
        Values {
            preferences: model.preferences().clone(),
            commands: model.store().list().unwrap_or_default(),
            recent: model.store().recent_colors().unwrap_or_default(),
        }
    }

    fn refresh(&self, island: &Island, cx: &mut AsyncApp) {
        island.view.update(cx, |view, cx| {
            self.populate(view.palette_mut());
            cx.notify();
        });
        let values = self.values();
        let _ = island.settings.window.update(cx, |_, window, cx| {
            island
                .settings
                .capture_page
                .update(cx, |page, cx| page.set_values(values, window, cx));
        });
    }

    fn warm(&self, cx: &AsyncApp) {
        let mac = self.mac.clone();
        cx.background_spawn(async move { mac.warm_recognizer() })
            .detach();
    }

    fn private_windows(&self) -> Vec<u32> {
        let mut private = self
            .windows
            .borrow()
            .iter()
            .map(|surface| surface.id)
            .collect::<Vec<_>>();
        private.extend(self.notice.borrow().as_ref().map(|surface| surface.id));
        private.extend(self.recording.borrow().private_windows());
        private
    }

    /// Follows the one sharing setting; `Island::set_captures_shown` is the way to change it.
    pub(crate) fn set_sharing(&self, island: &Island, shows: bool, cx: &mut AsyncApp) {
        let mut preferences = self.model.borrow().preferences().clone();
        if preferences.show_own_windows != shows {
            preferences.show_own_windows = shows;
            let result = self.model.borrow_mut().update_preferences(preferences);
            if let Err(error) = result {
                eprintln!("Capture could not save the sharing setting: {error}");
            }
        }
        self.share_windows();
        self.refresh(island, cx);
    }

    fn share_windows(&self) {
        let sharing = self.model.borrow().preferences().into();
        platform::apply_window_sharing(sharing, &self.private_windows());
    }

    fn register_all(self: &Rc<Self>, island: &Rc<Island>, cx: &mut AsyncApp) {
        for command in Command::ALL {
            if let Err(error) = self.register(island, command, cx) {
                eprintln!(
                    "Could not restore the shortcut for {}: {error}",
                    command.title()
                );
            }
        }
    }

    fn register(
        self: &Rc<Self>,
        island: &Rc<Island>,
        command: Command,
        cx: &AsyncApp,
    ) -> Result<(), ShortcutRegistrationError> {
        self.shortcuts
            .borrow_mut()
            .retain(|(key, _)| *key != command);
        let chord = self
            .model
            .borrow()
            .store()
            .command(command)
            .ok()
            .and_then(|value| value.hotkey)
            .and_then(chord_from_hotkey);
        let Some(chord) = chord else { return Ok(()) };
        let island = Rc::downgrade(island);
        let (executor, app) = (cx.foreground_executor().clone(), cx.clone());
        let registration = ChordRegistration::register(chord, move || {
            let (island, mut app) = (island.clone(), app.clone());
            executor
                .spawn(async move {
                    if let Some(island) = island.upgrade()
                        && let Some(runtime) = island.capture_feature.get()
                    {
                        runtime.run(&island, command, &mut app).await;
                    }
                })
                .detach();
        })?;
        self.shortcuts.borrow_mut().push((command, registration));
        Ok(())
    }

    fn change(self: &Rc<Self>, island: &Rc<Island>, change: Change, cx: &mut AsyncApp) {
        let mut preferences = self.model.borrow().preferences().clone();
        match change {
            Change::Feature(Feature::Screenshots, enabled) => preferences.screenshots = enabled,
            Change::Feature(Feature::ColorPicker, enabled) => preferences.color_picker = enabled,
            Change::Feature(Feature::Recording, enabled) => preferences.recording.enabled = enabled,
            Change::RecordingAudio(enabled) => preferences.recording.system_audio = enabled,
            Change::RecordingMicrophone(enabled) => preferences.recording.microphone = enabled,
            Change::RecordingCodec(codec) => preferences.recording.codec = codec,
            Change::RecordingContainer(container) => preferences.recording.container = container,
            Change::Sharing(enabled) => {
                island.set_captures_shown(enabled, cx);
                return;
            }
            Change::EditAfterCapture(enabled) => preferences.edit_after_capture = enabled,
            Change::Destination(destination) => preferences.destination = destination,
            Change::Format(format) => preferences.color_format = format,
            Change::Copy(color) => {
                let result = self.model.borrow().copy_recent(color, &*self.mac);
                match result {
                    Ok(notice) => self.feedback(island, feedback(notice), cx),
                    Err(error) => self.error(island, error, "eyedropper", cx),
                }
                return;
            }
            Change::Folder | Change::RecordingFolder => {
                let recording = matches!(change, Change::RecordingFolder);
                let current = if recording {
                    preferences.recording.folder.as_deref()
                } else {
                    preferences.screenshot_folder.as_deref()
                };
                let runtime = self.clone();
                let island = island.clone();
                let (executor, app) = (cx.foreground_executor().clone(), cx.clone());
                platform::choose_screenshot_folder(current, move |folder| {
                    if let Some(folder) = folder {
                        executor
                            .spawn(async move {
                                let mut app = app;
                                let mut preferences = runtime.model.borrow().preferences().clone();
                                if recording {
                                    preferences.recording.folder = Some(folder);
                                } else {
                                    preferences.screenshot_folder = Some(folder);
                                }
                                runtime.preferences(&island, preferences, &mut app);
                            })
                            .detach();
                    }
                });
                return;
            }
            Change::Alias(command, alias) => {
                self.command(island, command, |settings| settings.alias = Some(alias), cx);
                return;
            }
            Change::Visibility(command, shown) => {
                self.command(island, command, |settings| settings.shown = shown, cx);
                return;
            }
            Change::Shortcut(command, hotkey) => {
                self.command(island, command, |settings| settings.hotkey = hotkey, cx);
                if let Err(error) = self.register(island, command, cx) {
                    eprintln!(
                        "Could not register the shortcut for {}: {error}",
                        command.title()
                    );
                    let mut notice = Feedback::message(
                        "macOS did not take this shortcut. Record another one.",
                        command.icon().0,
                    );
                    notice.failure = true;
                    notice.action = Some(NoticeAction::Settings);
                    self.feedback(island, notice, cx);
                }
                return;
            }
            Change::Record(recording) => {
                if recording {
                    self.shortcuts.borrow_mut().clear();
                    let _ = islandcast_mac::set_launcher_shortcut(None);
                    let page = island.settings.capture_page.clone();
                    let (executor, app) = (cx.foreground_executor().clone(), cx.clone());
                    let recorder = KeyCapture::start(move |chord| {
                        let (page, mut app) = (page.clone(), app.clone());
                        executor
                            .spawn(async move {
                                page.update(&mut app, |view, cx| view.key_pressed(chord, cx));
                            })
                            .detach();
                        true
                    });
                    if recorder.is_none() {
                        island
                            .settings
                            .capture_page
                            .update(cx, |page, cx| page.stop_recording(cx));
                    }
                    self.recorder.replace(recorder);
                } else {
                    self.recorder.take();
                    island.register_shortcut();
                    self.register_all(island, cx);
                }
                return;
            }
        }
        self.preferences(island, preferences, cx);
    }

    fn command(
        self: &Rc<Self>,
        island: &Rc<Island>,
        command: Command,
        change: impl FnOnce(&mut CommandSettings),
        cx: &mut AsyncApp,
    ) {
        let result = (|| {
            let model = self.model.borrow();
            let store = model.store();
            let mut value = store.command(command)?;
            change(&mut value);
            store.save_command(command, &value)
        })();
        if let Err(error) = result {
            self.error(island, error.into(), command.icon().0, cx);
        }
        self.refresh(island, cx);
    }

    fn preferences(
        self: &Rc<Self>,
        island: &Rc<Island>,
        preferences: islandcast_core::capture::Preferences,
        cx: &mut AsyncApp,
    ) {
        let screenshots = preferences.screenshots;
        let recording = preferences.recording.enabled;
        let previously_enabled = self.model.borrow().preferences().screenshots;
        let result = self.model.borrow_mut().update_preferences(preferences);
        match result {
            Ok(()) => {
                if !screenshots {
                    self.close_windows(cx);
                    if self.ocr_progress.take() == Some(self.notice_id.get())
                        && let Some(surface) = self.notice.take()
                    {
                        surface.close(cx);
                    }
                } else if !previously_enabled {
                    self.warm(cx);
                }
                if !recording {
                    self.disable_recording(island, cx);
                }
                self.share_windows();
            }
            Err(error) => self.error(island, error, "camera", cx),
        }
        self.refresh(island, cx);
    }

    async fn run(self: &Rc<Self>, island: &Rc<Island>, command: Command, cx: &mut AsyncApp) {
        if island.launcher.is_visible() {
            let _ = island.window.update(cx, |_, _, cx| {
                island.morph.update(cx, |morph, cx| morph.close_now(cx));
            });
            Island::finish_hide(island, cx);
        }
        if command.feature() == Feature::Recording {
            self.record_command(island, command, cx).await;
            return;
        }
        let start = self.model.borrow_mut().run(command, &*self.mac);
        let mac = self.mac.with_private_windows(self.private_windows());
        match start {
            Ok(Start::Busy) => {}
            Err(error) => self.error(island, error, command.icon().0, cx),
            Ok(Start::Screen(job, sharing, cancel)) => {
                let result = cx
                    .background_spawn(async move { mac.screen(sharing, &cancel) })
                    .await;
                let output = self.model.borrow_mut().finish_screen(job, result);
                self.output(island, output, cx);
            }
            Ok(Start::Freeze(job, sharing, cancel)) => {
                let result = cx
                    .background_spawn(async move { mac.freeze(sharing, &cancel) })
                    .await;
                let result = self
                    .model
                    .borrow_mut()
                    .accept_frozen(job, result, &*self.mac);
                match result {
                    Ok(stills) => self.selector(island, job, stills, cx),
                    Err(error) => self.error(island, error, command.icon().0, cx),
                }
            }
            Ok(Start::Edit(job, editor)) => self.editor(island, job, editor, cx),
            Ok(Start::Sample(job)) => {
                let (runtime, owner) = (self.clone(), island.clone());
                let (executor, app) = (cx.foreground_executor().clone(), cx.clone());
                if let Err(error) = platform::sample_color(move |result| {
                    executor
                        .spawn(async move {
                            let mut app = app;
                            runtime.sampled(&owner, job, result, &mut app);
                        })
                        .detach();
                }) {
                    self.sampled(island, job, Err(error), cx);
                }
            }
        }
    }

    fn sampled(
        self: &Rc<Self>,
        island: &Rc<Island>,
        job: Job,
        result: Result<Option<islandcast_core::capture::Color>, Error>,
        cx: &mut AsyncApp,
    ) {
        let outcome = self
            .model
            .borrow_mut()
            .finish_color(job, result, &*self.mac);
        match outcome {
            Ok(Output::Notice(notice)) => {
                self.refresh(island, cx);
                self.feedback(island, feedback(notice), cx);
            }
            Ok(_) => {}
            Err(error) => self.error(island, error, "eyedropper", cx),
        }
    }

    fn selector(self: &Rc<Self>, island: &Rc<Island>, job: Job, frozen: Frozen, cx: &mut AsyncApp) {
        let frozen = Rc::new(frozen);
        let pointer = platform::pointer().unwrap_or_default();
        let focused_id = frozen.display_at(pointer).id;
        let mut surfaces = Vec::new();
        for display in frozen.displays() {
            let Some(frame) = platform::selection_frame(display.frame) else {
                break;
            };
            let (runtime, island, frozen) = (self.clone(), island.clone(), frozen.clone());
            let created = cx.update(|cx| {
                let surface = cx
                    .open_window(panel_options(frame.width, frame.height), |window, cx| {
                        let view = cx.new(|cx| Selector::new(frozen.clone(), display, cx));
                        view.update(cx, |view, cx| view.focus(window, cx));
                        cx.subscribe(&view, move |_, pick: &Pick, cx| {
                            let (runtime, island, frozen, pick) =
                                (runtime.clone(), island.clone(), frozen.clone(), *pick);
                            cx.spawn(async move |cx| {
                                runtime.picked(&island, job, &frozen, pick, cx)
                            })
                            .detach();
                        })
                        .detach();
                        view
                    })
                    .ok()?;
                adopt(surface.into(), cx)
            });
            let Some(surface) = created else { break };
            surfaces.push((surface, frame, display.id));
        }
        if surfaces.len() != frozen.displays().len() {
            for (surface, _, _) in surfaces {
                surface.close(cx);
            }
            self.model.borrow_mut().cancel(job);
            self.error(island, Error::Unavailable, "camera", cx);
            return;
        }
        for (surface, frame, _) in &surfaces {
            surface.panel.place(Some(*frame));
        }
        if let Some((focused, _, _)) = surfaces.iter().find(|(_, _, id)| *id == focused_id) {
            focused.panel.make_key();
        }
        self.windows
            .replace(surfaces.into_iter().map(|(surface, ..)| surface).collect());
    }

    fn picked(
        self: &Rc<Self>,
        island: &Rc<Island>,
        job: Job,
        frozen: &Frozen,
        pick: Pick,
        cx: &mut AsyncApp,
    ) {
        if !self.model.borrow().is_active(job) {
            return;
        }
        let selection = match pick {
            Pick::Selection(selection) => selection,
            Pick::Display => Selection::Display(platform::pointer().unwrap_or_default()),
        };
        let output = self.model.borrow_mut().select(job, frozen, selection);
        if matches!(output, Err(Error::WindowUnavailable | Error::Inactive)) {
            return;
        }
        self.close_windows(cx);
        self.output(island, output, cx);
    }

    fn editor(
        self: &Rc<Self>,
        island: &Rc<Island>,
        job: Job,
        editor: Box<Editor>,
        cx: &mut AsyncApp,
    ) {
        let Some(screen) = platform::editor_screen() else {
            self.model.borrow_mut().cancel(job);
            self.error(island, Error::Unavailable, "camera", cx);
            return;
        };
        let (width, height) = EditorView::<SystemText>::window_size(&editor, screen);
        let frame = Rect {
            x: screen.x + (screen.width - width) / 2.,
            y: screen.y + (screen.height - height) / 2.,
            width,
            height,
        };
        let (runtime, owner) = (self.clone(), island.clone());
        let created = cx.update(|cx| {
            let (window, _) =
                gpui_kit::open_window(panel_options(width, height), cx, move |window, cx| {
                    let view = cx.new(|cx| {
                        EditorView::new(editor, SystemText, screen, images(), window, cx)
                            .with_copy_event_source(platform::key_event_source)
                            .with_drag_name(platform::screenshot_stem)
                    });
                    view.update(cx, |view, cx| view.focus(window, cx));
                    cx.subscribe(&view, move |view, edit: &Edit, cx| {
                        let (runtime, owner, edit) = (runtime.clone(), owner.clone(), *edit);
                        cx.spawn(async move |cx| runtime.edit(&owner, job, &view, edit, cx))
                            .detach();
                    })
                    .detach();
                    view
                })
                .ok()?;
            adopt(window, cx)
        });
        if let Some(surface) = created {
            surface.panel.set_outline(
                Rect {
                    x: 0.0,
                    y: 0.0,
                    ..frame
                },
                f64::from(islandcast_ui::theme::radius::PANEL),
            );
            surface.panel.place(Some(frame));
            surface.panel.make_key();
            self.windows.replace(vec![surface]);
        } else {
            self.model.borrow_mut().cancel(job);
            self.error(island, Error::Unavailable, "camera", cx);
        }
    }

    fn edit(
        self: &Rc<Self>,
        island: &Rc<Island>,
        job: Job,
        view: &Entity<EditorView<SystemText>>,
        edit: Edit,
        cx: &mut AsyncApp,
    ) {
        if !self.model.borrow().is_active(job) {
            return;
        }
        match edit {
            Edit::Close => {
                self.model.borrow_mut().cancel(job);
                self.close_windows(cx);
            }
            Edit::SaveAs => {
                let folder = self
                    .model
                    .borrow()
                    .preferences()
                    .screenshot_folder
                    .clone()
                    .or_else(|| self.mac.downloads());
                let name = format!("{}.png", self.mac.screenshot_stem());
                let (runtime, island, view) = (self.clone(), island.clone(), view.clone());
                let (executor, app) = (cx.foreground_executor().clone(), cx.clone());
                platform::choose_save_as(folder.as_deref(), &name, move |path| {
                    if let Some(path) = path {
                        executor
                            .spawn(async move {
                                runtime.export(
                                    &island,
                                    job,
                                    &view,
                                    Edit::Save,
                                    Some(path),
                                    &mut app.clone(),
                                );
                            })
                            .detach();
                    }
                });
            }
            Edit::Copy | Edit::Save => self.export(island, job, view, edit, None, cx),
        }
    }

    fn export(
        self: &Rc<Self>,
        island: &Rc<Island>,
        job: Job,
        view: &Entity<EditorView<SystemText>>,
        edit: Edit,
        path: Option<PathBuf>,
        cx: &mut AsyncApp,
    ) {
        if !self.model.borrow().is_active(job) {
            return;
        }
        let result = view.read_with(cx, |view, _| view.render_export());
        let notice = result.and_then(|image| {
            let mut model = self.model.borrow_mut();
            if matches!(edit, Edit::Copy) {
                model.copy_edit(job, &image, &*self.mac)
            } else {
                model.save_edit(job, &image, path.as_deref(), &*self.mac)
            }
        });
        match notice {
            Ok(notice) => {
                self.close_windows(cx);
                self.feedback(island, feedback(notice), cx);
            }
            Err(error) => self.error(island, error, "camera", cx),
        }
    }

    fn close_windows(&self, cx: &mut AsyncApp) {
        for surface in self.windows.take() {
            surface.close(cx);
        }
    }

    fn output(
        self: &Rc<Self>,
        island: &Rc<Island>,
        result: Result<Output, Error>,
        cx: &mut AsyncApp,
    ) {
        match result {
            Ok(Output::Encode(job, image)) => {
                let (runtime, island) = (self.clone(), island.clone());
                cx.spawn(async move |cx| {
                    let result = cx
                        .background_spawn(async move { image.png().map(|png| (image, png)) })
                        .await;
                    let output =
                        runtime
                            .model
                            .borrow_mut()
                            .finish_still(job, result, &*runtime.mac);
                    runtime.output(&island, output, cx);
                })
                .detach();
            }
            Ok(Output::Silent) => {}
            Ok(Output::Edit(job, editor)) => self.editor(island, job, editor, cx),
            Ok(Output::Notice(notice)) => self.feedback(island, feedback(notice), cx),
            Err(error) => self.error(island, error, "camera", cx),
            Ok(Output::Recognize(job, image, cancellation)) => {
                let mut progress = Feedback::message("Recognizing text…", "text.viewfinder");
                progress.progress = true;
                self.feedback(island, progress, cx);
                let notice = self.notice_id.get();
                self.ocr_progress.set(Some(notice));
                let (runtime, mac, island) = (self.clone(), self.mac.clone(), island.clone());
                cx.spawn(async move |cx| {
                    let result = cx
                        .background_spawn(async move { mac.recognize(&image, &cancellation) })
                        .await;
                    let output = runtime
                        .model
                        .borrow_mut()
                        .finish_text(job, result, &*runtime.mac);
                    if runtime.ocr_progress.get() == Some(notice) {
                        runtime.ocr_progress.set(None);
                    }
                    if runtime.notice_id.get() == notice
                        && let Some(surface) = runtime.notice.take()
                    {
                        surface.close(cx);
                    }
                    runtime.output(&island, output, cx);
                })
                .detach();
            }
        }
    }

    fn error(
        self: &Rc<Self>,
        island: &Rc<Island>,
        error: Error,
        symbol: &'static str,
        cx: &mut AsyncApp,
    ) {
        if matches!(error, Error::Inactive) {
            return;
        }
        let mut feedback = Feedback::message(error.to_string(), symbol);
        feedback.failure = true;
        if matches!(error, Error::Off(_)) {
            feedback.action = Some(NoticeAction::Settings);
        }
        self.feedback(island, feedback, cx);
    }

    fn feedback(self: &Rc<Self>, island: &Rc<Island>, feedback: Feedback, cx: &mut AsyncApp) {
        if let Some(surface) = self.notice.take() {
            surface.close(cx);
        }
        let Some(frame) = Island::resting_frame().or_else(platform::editor_screen) else {
            return;
        };
        let height = 32.;
        let width = 300.;
        let frame = Rect {
            x: frame.x + (frame.width - width) / 2.,
            y: frame.y + frame.height - height,
            width,
            height,
        };
        let id = self.notice_id.get().wrapping_add(1);
        self.notice_id.set(id);
        let progress = feedback.progress;
        let clickable = feedback.action.is_some();
        let owner = island.clone();
        let runtime = self.clone();
        let created = cx.update(|cx| {
            let window = cx
                .open_window(panel_options(width, height), |_, cx| {
                    let view = cx.new(|_| NoticeView::new(feedback, images()));
                    cx.subscribe(&view, move |_, action: &NoticeAction, cx| {
                        let (runtime, owner, action) =
                            (runtime.clone(), owner.clone(), action.clone());
                        cx.spawn(async move |cx| {
                            if runtime.notice_id.get() == id
                                && let Some(surface) = runtime.notice.take()
                            {
                                surface.close(cx);
                            }
                            match action {
                                NoticeAction::Settings => owner.show_settings(
                                    Some(islandcast_core::settings::tab::Tab::Capture),
                                    cx,
                                ),
                                NoticeAction::Reveal(path) => {
                                    islandcast_mac::show_in_finder(&path.to_string_lossy())
                                }
                            }
                        })
                        .detach();
                    })
                    .detach();
                    view
                })
                .ok()?;
            adopt(window.into(), cx)
        });
        if let Some(surface) = created {
            platform::set_notice_interaction(
                &surface.panel,
                if clickable {
                    platform::NoticeInteraction::Clickable
                } else {
                    platform::NoticeInteraction::PassThrough
                },
            );
            surface.panel.place(Some(frame));
            self.notice.replace(Some(surface));
        }
        if !progress {
            let runtime = self.clone();
            cx.spawn(async move |cx| {
                cx.background_executor().timer(Duration::from_secs(3)).await;
                if runtime.notice_id.get() == id
                    && let Some(surface) = runtime.notice.take()
                {
                    surface.close(cx);
                }
            })
            .detach();
        }
    }
}

fn adopt(window: AnyWindowHandle, cx: &mut App) -> Option<Surface> {
    let native = window
        .update(cx, |_, window, _| platform::surface(window))
        .ok()
        .flatten();
    let Some((panel, id)) = native else {
        let _ = window.update(cx, |_, window, _| window.remove_window());
        return None;
    };
    Some(Surface { window, panel, id })
}

fn feedback(notice: Notice) -> Feedback {
    match notice {
        Notice::Text(text) => Feedback::message(text, "text.viewfinder"),
        Notice::Color { text, color } => Feedback {
            color: Some(color),
            ..Feedback::message(text, "eyedropper")
        },
        Notice::Copied => Feedback::message("Copied", "camera"),
        Notice::Saved(folder) => {
            let name = folder
                .file_name()
                .unwrap_or(folder.as_os_str())
                .to_string_lossy();
            Feedback::message(format!("Saved to {name}"), "camera")
        }
    }
}
