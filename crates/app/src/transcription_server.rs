use std::path::PathBuf;

use gpui_kit::{AnyView, App, AppContext, Context, Entity, EventEmitter, Global, Window};
use islandcast_core::{downloads_extras::speech_use::SpeechUse, transcription_server::Preferences};
use islandcast_mac::transcription_server::{Server, sweep_uploads};
use islandcast_ui::transcription_server::{Intent, Page, Snapshot};

struct Active(Entity<Sharing>);
impl Global for Active {}

struct Sharing {
    folder: PathBuf,
    model: PathBuf,
    speech: SpeechUse,
    server: Option<Server>,
    preferences: Preferences,
    feedback: Option<String>,
    /// Counts started servers, so a late failure of a replaced one is ignored.
    generation: u64,
    failed: async_channel::Sender<u64>,
}

struct Changed;
impl EventEmitter<Changed> for Sharing {}

pub(super) fn setup(speech: SpeechUse, cx: &mut App) {
    let Some((folder, home)) = super::data_folder().zip(std::env::var_os("HOME")) else {
        return;
    };
    sweep_uploads();
    let preferences = Preferences::load(&folder);
    let (failed, failures) = async_channel::unbounded();
    let mut sharing = Sharing {
        folder,
        model: super::speech_models(&PathBuf::from(home)),
        speech,
        server: None,
        preferences,
        feedback: None,
        generation: 0,
        failed,
    };
    sharing.apply();
    let sharing = cx.new(|cx: &mut Context<Sharing>| {
        cx.on_app_quit(|sharing, _| {
            sharing.server = None;
            async {}
        })
        .detach();
        cx.spawn(async move |sharing, cx| {
            while let Ok(generation) = failures.recv().await {
                let updated = sharing.update(cx, |sharing, cx| {
                    if generation == sharing.generation && sharing.server.take().is_some() {
                        sharing.feedback = Some(
                            "Transcription sharing stopped. Turn it off and on to restart it."
                                .into(),
                        );
                        cx.emit(Changed);
                    }
                });
                if updated.is_err() {
                    break;
                }
            }
        })
        .detach();
        sharing
    });
    cx.set_global(Active(sharing));
}

pub(super) fn pane(window: &mut Window, cx: &mut App) -> AnyView {
    let sharing = cx.try_global::<Active>().map(|active| active.0.clone());
    let snapshot = sharing
        .as_ref()
        .map_or_else(Snapshot::default, |sharing| sharing.read(cx).snapshot());
    let page = cx.new(|cx| Page::new(snapshot, window, cx));
    if let Some(sharing) = sharing {
        let shown = page.downgrade();
        let changed = cx.subscribe(&sharing, move |sharing, _: &Changed, cx| {
            let snapshot = sharing.read(cx).snapshot();
            shown
                .update(cx, |page, cx| page.set_snapshot(snapshot, cx))
                .ok();
        });
        cx.observe_release(&page, move |_, _| drop(changed))
            .detach();
        cx.subscribe(&page, move |page, intent: &Intent, cx| {
            let snapshot = sharing.update(cx, |sharing, _| {
                sharing.handle(*intent);
                sharing.snapshot()
            });
            page.update(cx, |page, cx| page.set_snapshot(snapshot, cx));
        })
        .detach();
    }
    page.into()
}

impl Sharing {
    fn snapshot(&self) -> Snapshot {
        Snapshot {
            preferences: self.preferences,
            listening: self.server.is_some(),
            feedback: self.feedback.clone(),
        }
    }

    fn apply(&mut self) {
        self.server = None;
        self.feedback = None;
        self.generation += 1;
        if self.preferences.enabled {
            let (failed, generation) = (self.failed.clone(), self.generation);
            match Server::start(
                self.preferences.port,
                self.model.clone(),
                self.speech.clone(),
                move || {
                    let _ = failed.try_send(generation);
                },
            ) {
                Ok(server) => self.server = Some(server),
                Err(error) => self.feedback = Some(error.to_string()),
            }
        }
    }

    fn handle(&mut self, intent: Intent) {
        let mut preferences = self.preferences;
        match intent {
            Intent::Enable(enabled) => preferences.enabled = enabled,
            Intent::Port(port) => preferences.port = port,
            Intent::CopyToken => {
                self.feedback = self.server.as_ref().map(|server| {
                    if server.copy_token() {
                        "Token copied."
                    } else {
                        "Could not copy the token."
                    }
                    .into()
                });
                return;
            }
            Intent::RegenerateToken => {
                self.feedback = self.server.as_ref().map(|server| match server.regenerate_token() {
                    Ok(()) => "New token saved.".into(),
                    Err(_) => "Could not save a new token in the Keychain. The current token still works.".into(),
                });
                return;
            }
        }
        if preferences == self.preferences {
            return;
        }
        match preferences.save(&self.folder) {
            Ok(()) => {
                self.preferences = preferences;
                self.apply();
            }
            Err(_) => self.feedback = Some("Could not save transcription sharing settings.".into()),
        }
    }
}
