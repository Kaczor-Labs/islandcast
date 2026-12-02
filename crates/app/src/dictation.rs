// Behavior reference: Tinycast/Features/Dictation/Service/DictationCoordinator.swift and
// Tinycast/Features/Notchcast/DictationIslandCoordinator.swift.
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, Mutex, mpsc};

use gpui_kit::{App, AppContext, ClipboardItem, Global};
use islandcast_core::chord::{self, Capture, Chord};
use islandcast_core::dictation::{
    Destination, Mode, PREFERENCES_FILE, Phase, Preferences, Session, Token, format_text,
};
use islandcast_core::downloads_extras::Cancellation;
use islandcast_core::downloads_extras::speech_use::{SpeechUse, UserSpeech};
use islandcast_core::settings::tab::Tab;
use islandcast_core::text_items::placeholders::Expansion;
use islandcast_core::text_items::snippets::{Editor, Insertion};
use islandcast_mac::dictation::{self as mic, Command};
use islandcast_mac::downloads_extras::parakeet;
use islandcast_mac::hyper_key::KeyCapture;
use islandcast_mac::text_items::{TextTarget, request_accessibility};
use islandcast_mac::{ActionShortcut, ShortcutPhase};
use islandcast_ui::dictation::Change;
use islandcast_ui::settings::EndRecording;

use crate::{Island, downloads_extras};

struct Active(Rc<Runtime>);
impl Global for Active {}

struct Run {
    token: Token,
    capture: mpsc::Sender<Command>,
    cancellation: Cancellation,
    reservation: Option<UserSpeech>,
    target: Option<TextTarget>,
    destination: Destination,
}

struct Runtime {
    island: Rc<Island>,
    folder: PathBuf,
    model: PathBuf,
    speech: SpeechUse,
    hardware: Arc<Mutex<()>>,
    preferences: Cell<Preferences>,
    recorder: RefCell<Option<KeyCapture>>,
    shortcut: RefCell<Option<(ActionShortcut, Rc<()>)>>,
    key_down: Cell<bool>,
    session: RefCell<Session>,
    run: RefCell<Option<Run>>,
}

pub(super) fn preferences() -> Preferences {
    super::read(PREFERENCES_FILE)
        .map_or_else(Preferences::default, |text| Preferences::from_json(&text))
}

pub(super) fn setup(island: &Rc<Island>, cx: &mut App) {
    let (Some(folder), Some(home)) = (super::data_folder(), std::env::var_os("HOME")) else {
        return;
    };
    let runtime = Rc::new(Runtime {
        island: island.clone(),
        folder,
        model: downloads_extras::speech_model_dir(&PathBuf::from(home)),
        speech: downloads_extras::speech_access(cx),
        hardware: Arc::default(),
        preferences: Cell::new(preferences()),
        recorder: RefCell::default(),
        shortcut: RefCell::default(),
        key_down: Cell::default(),
        session: RefCell::default(),
        run: RefCell::default(),
    });
    cx.set_global(Active(runtime.clone()));
    let (folder, hardware) = (runtime.folder.clone(), runtime.hardware.clone());
    cx.background_spawn(async move {
        let _hardware = hardware.lock().expect("dictation hardware lock");
        mic::recover_volume(&folder);
    })
    .detach();

    cx.subscribe(&island.settings.dictation_page, {
        let runtime = runtime.clone();
        move |_, change: &Change, cx| {
            let (runtime, change) = (runtime.clone(), *change);
            cx.spawn(async move |cx| match change {
                Change::ManageModel => runtime.island.show_settings(Some(Tab::Downloads), cx),
                _ => cx.update(|cx| runtime.change(change, cx)),
            })
            .detach();
        }
    })
    .detach();
    cx.subscribe(&island.settings.view, {
        let runtime = runtime.clone();
        move |_, _: &EndRecording, cx| {
            let runtime = runtime.clone();
            cx.defer(move |cx| runtime.end_recording_shortcut(cx));
        }
    })
    .detach();
    cx.on_app_quit({
        let runtime = runtime.clone();
        move |cx| {
            runtime.recorder.borrow_mut().take();
            runtime.shortcut.borrow_mut().take();
            runtime.cancel();
            let hardware = runtime.hardware.clone();
            cx.background_spawn(async move {
                drop(hardware.lock().expect("dictation hardware lock"));
            })
        }
    })
    .detach();
    let problem = runtime.bind(runtime.preferences.get(), cx).err();
    runtime.publish_settings(problem, cx);
}

impl Runtime {
    fn publish_settings(&self, note: Option<String>, cx: &mut App) {
        let listening = self.recorder.borrow().is_some();
        self.island.settings.dictation_page.update(cx, |page, cx| {
            page.set_state(self.preferences.get(), listening, note, cx);
        });
    }

    fn bind(self: &Rc<Self>, preferences: Preferences, cx: &App) -> Result<(), String> {
        self.shortcut.borrow_mut().take();
        self.key_down.set(false);
        let Some(chord) = preferences
            .shortcut
            .filter(|chord| preferences.enabled && chord.is_valid())
        else {
            return Ok(());
        };
        let executor = cx.foreground_executor().clone();
        let app = cx.to_async();
        let weak = Rc::downgrade(self);
        let binding = Rc::new(());
        let current = Rc::downgrade(&binding);
        let key = ActionShortcut::register_phases(chord, move |phase| {
            let (weak, app, current) = (weak.clone(), app.clone(), current.clone());
            executor
                .spawn(async move {
                    if current.strong_count() > 0
                        && let Some(runtime) = weak.upgrade()
                    {
                        app.update(|cx| runtime.key(phase, cx));
                    }
                })
                .detach();
        })
        .map_err(|_| "This shortcut is already in use or unavailable.".to_owned())?;
        self.shortcut.replace(Some((key, binding)));
        Ok(())
    }

    fn change(self: &Rc<Self>, change: Change, cx: &mut App) {
        let mut preferences = self.preferences.get();
        match change {
            Change::Enabled(enabled) => preferences.enabled = enabled,
            _ if !preferences.enabled => return,
            Change::Mode(mode) => preferences.mode = mode,
            Change::Destination(destination) => preferences.destination = destination,
            Change::Clear => preferences.shortcut = None,
            Change::Record => return self.record_shortcut(cx),
            Change::GrantAccessibility => {
                request_accessibility();
                return;
            }
            Change::ManageModel => return,
        }
        self.set_preferences(preferences, cx);
    }

    fn set_preferences(self: &Rc<Self>, next: Preferences, cx: &mut App) {
        let previous = self.preferences.get();
        self.cancel();
        self.publish_pill(cx);
        let was_recording = self.recorder.borrow_mut().take().is_some();
        let rebind =
            was_recording || next.enabled != previous.enabled || next.shortcut != previous.shortcut;
        if rebind && let Err(error) = self.bind(next, cx) {
            let _ = self.bind(previous, cx);
            self.publish_settings(Some(error), cx);
            return;
        }
        self.preferences.set(next);
        let result = super::write_settings_file(&self.folder, PREFERENCES_FILE, &next.to_json());
        self.publish_settings(
            result
                .err()
                .map(|_| "Could not save Dictation settings.".to_owned()),
            cx,
        );
    }

    fn record_shortcut(self: &Rc<Self>, cx: &mut App) {
        if self.recorder.borrow().is_some() {
            return self.end_recording_shortcut(cx);
        }
        self.cancel();
        self.publish_pill(cx);
        self.shortcut.borrow_mut().take();
        self.key_down.set(false);
        let weak = Rc::downgrade(self);
        let executor = cx.foreground_executor().clone();
        let app = cx.to_async();
        let monitor = self.island.hyper_key.capture(move |chord| {
            let (weak, app) = (weak.clone(), app.clone());
            executor
                .spawn(async move {
                    if let Some(runtime) = weak.upgrade() {
                        app.update(|cx| runtime.recorded(chord, cx));
                    }
                })
                .detach();
            true
        });
        if monitor.is_some() {
            self.recorder.replace(monitor);
            self.publish_settings(None, cx);
        } else {
            let _ = self.bind(self.preferences.get(), cx);
            self.publish_settings(Some("Could not open the shortcut recorder.".into()), cx);
        }
    }

    fn recorded(self: &Rc<Self>, chord: Chord, cx: &mut App) {
        if self.recorder.borrow().is_none() {
            return;
        }
        let mut preferences = self.preferences.get();
        match chord::capture(chord) {
            Capture::Ignore => return,
            Capture::Cancel => return self.end_recording_shortcut(cx),
            Capture::Clear => preferences.shortcut = None,
            Capture::Bind(chord) => preferences.shortcut = Some(chord),
        }
        self.set_preferences(preferences, cx);
    }

    fn end_recording_shortcut(self: &Rc<Self>, cx: &mut App) {
        if self.recorder.borrow_mut().take().is_some() {
            let problem = self.bind(self.preferences.get(), cx).err();
            self.publish_settings(problem, cx);
        }
    }

    fn key(self: &Rc<Self>, phase: ShortcutPhase, cx: &mut App) {
        let preferences = self.preferences.get();
        if !preferences.enabled || self.shortcut.borrow().is_none() {
            return;
        }
        match phase {
            ShortcutPhase::Pressed if !self.key_down.replace(true) => {
                let phase = self.session.borrow().phase();
                match phase {
                    None => self.start(preferences.destination, cx),
                    Some(Phase::Recording) if preferences.mode == Mode::Toggle => self.finish(cx),
                    Some(Phase::Transcribing) => {
                        self.cancel();
                        self.publish_pill(cx);
                    }
                    _ => {}
                }
            }
            ShortcutPhase::Released
                if self.key_down.replace(false)
                    && self.session.borrow_mut().release(preferences.mode) =>
            {
                self.stop_capture(cx);
            }
            _ => {}
        }
    }

    fn start(self: &Rc<Self>, destination: Destination, cx: &mut App) {
        if !parakeet::installed(&self.model) {
            return self.notice("Download Parakeet Ultra in Dictation settings first.", cx);
        }
        let target = destination.pastes().then(TextTarget::frontmost).transpose();
        if target.is_err() && !destination.copies() {
            return self.notice(
                "Focus a text field and grant Accessibility for Dictation.",
                cx,
            );
        }
        let target = target.ok().flatten();
        let Some(reservation) = self.speech.yield_to_user() else {
            return self.notice("Speech is finishing. Try again in a moment.", cx);
        };
        let Some(token) = self.session.borrow_mut().start() else {
            return;
        };
        let (send, receive) = mpsc::channel();
        let (result, captured) = async_channel::bounded(1);
        let (folder, hardware, capture) =
            (self.folder.clone(), self.hardware.clone(), send.clone());
        let worker = std::thread::Builder::new()
            .name("dictation-capture".into())
            .spawn(move || {
                let _hardware = hardware.lock().expect("dictation hardware lock");
                let result_value = mic::record(&folder, capture, receive);
                let _ = result.try_send(result_value);
            });
        if worker.is_err() {
            self.session.borrow_mut().cancel();
            return self.notice("Could not start Dictation.", cx);
        }

        self.run.replace(Some(Run {
            token,
            capture: send,
            cancellation: Cancellation::default(),
            reservation: Some(reservation),
            target,
            destination,
        }));
        self.publish_pill(cx);
        let runtime = self.clone();
        cx.spawn(async move |cx| {
            let result = captured
                .recv()
                .await
                .unwrap_or(Err(mic::Error::Unavailable));
            cx.update(|cx| runtime.captured(token, result, cx));
        })
        .detach();
    }

    fn finish(&self, cx: &mut App) {
        if self.session.borrow_mut().finish() {
            self.stop_capture(cx);
        }
    }

    fn stop_capture(&self, cx: &mut App) {
        if let Some(run) = self.run.borrow().as_ref() {
            let _ = run.capture.send(Command::Finish);
        }
        self.publish_pill(cx);
    }

    fn captured(self: &Rc<Self>, token: Token, result: Result<Vec<f32>, mic::Error>, cx: &mut App) {
        if !self.session.borrow().current(token) {
            return;
        }
        let samples = match result {
            Ok(samples) => samples,
            Err(error) => {
                self.cancel();
                self.publish_pill(cx);
                return self.notice(&error.to_string(), cx);
            }
        };
        self.session.borrow_mut().finish();
        self.publish_pill(cx);
        let Some((reservation, cancellation)) = self
            .run
            .borrow_mut()
            .as_mut()
            .and_then(|run| Some((run.reservation.take()?, run.cancellation.clone())))
        else {
            return;
        };
        let model = self.model.clone();
        let transcription = cx.background_spawn(async move {
            parakeet::transcribe_dictation(&model, reservation, &samples, &cancellation)
        });
        let runtime = self.clone();
        cx.spawn(async move |cx| match transcription.await {
            Ok(text) => runtime.deliver(token, text, cx).await,
            Err(_) => cx.update(|cx| {
                if runtime.complete(token, cx) {
                    runtime.notice("Could not transcribe Dictation.", cx);
                }
            }),
        })
        .detach();
    }

    async fn deliver(self: &Rc<Self>, token: Token, text: String, cx: &mut gpui_kit::AsyncApp) {
        let Some((target, destination)) = self
            .run
            .borrow()
            .as_ref()
            .filter(|run| run.token == token)
            .map(|run| (run.target.clone(), run.destination))
        else {
            return;
        };
        let current = || self.session.borrow().current(token);
        let plain = format_text(&text, None);
        let mut paste_failed = destination.pastes();
        if !plain.is_empty()
            && let Some(target) = target
        {
            let field = target.read().ok();
            let expansion = Expansion {
                text: format_text(
                    &plain,
                    field.as_ref().and_then(|field| field.caret_context()),
                ),
                cursor: None,
            };
            let executor = cx.background_executor().clone();
            paste_failed = crate::text_items::deliver_text(
                &target,
                &expansion,
                Insertion::Explicit,
                || current() && target.still_focused(),
                &executor,
            )
            .await
            .is_err();
        }
        cx.update(|cx| {
            if !self.complete(token, cx) {
                return;
            }
            if plain.is_empty() {
                self.notice("No speech detected.", cx);
                return;
            }
            if destination.copies() {
                cx.write_to_clipboard(ClipboardItem::new_string(plain));
            }
            if paste_failed {
                self.notice(
                    if destination.copies() {
                        "Dictation copied. The original text field is unavailable."
                    } else {
                        "Dictation could not paste into the original text field."
                    },
                    cx,
                );
            }
        });
    }

    fn complete(&self, token: Token, cx: &mut App) -> bool {
        if !self.session.borrow_mut().complete(token) {
            return false;
        }
        self.run.borrow_mut().take();
        self.publish_pill(cx);
        true
    }

    fn cancel(&self) {
        self.session.borrow_mut().cancel();
        if let Some(run) = self.run.borrow_mut().take() {
            run.cancellation.cancel();
            let _ = run.capture.send(Command::Cancel);
        }
    }

    fn publish_pill(&self, cx: &mut App) {
        let phase = self.session.borrow().phase();
        self.island
            .pill_view
            .update(cx, |pill, cx| pill.set_dictation(phase, pill_action, cx));
        let width = phase.map(|_| 145.0);
        if self.island.dictation_pill_width.replace(width) != width {
            let island = self.island.clone();
            cx.spawn(async move |cx| {
                if island.pill.is_visible() {
                    island.place_now(cx);
                }
            })
            .detach();
        }
    }

    fn notice(&self, text: &str, cx: &mut App) {
        self.publish_settings(Some(text.into()), cx);
        downloads_extras::speech_notice(text, cx);
    }
}

fn pill_action(cx: &mut App) {
    let Some(runtime) = cx.try_global::<Active>().map(|active| active.0.clone()) else {
        return;
    };
    let phase = runtime.session.borrow().phase();
    match phase {
        Some(Phase::Recording) => runtime.finish(cx),
        Some(Phase::Transcribing) => {
            runtime.cancel();
            runtime.publish_pill(cx);
        }
        None => {}
    }
}
