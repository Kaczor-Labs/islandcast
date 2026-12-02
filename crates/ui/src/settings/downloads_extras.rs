// Ported from Tinycast, Tinycast/Features/Calculator/UI/CalculatorCoordinator.swift
// and Tinycast/Features/CustomCommands/Settings/CommandsSettingsView.swift,
// commit ea30b309809b1337a7716c4239a28a119d831fc5, AGPL-3.0-or-later.
// Download and Small Tools controls follow the feature commands' reference presentation.

//! Grouped Settings pages for the download extras.

use gpui_kit::base::Disableable;
use gpui_kit::base::TestSupportExt;
use gpui_kit::component::button::{Button, ButtonVariant};
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::progress::Progress;
use gpui_kit::component::{ActiveTheme, Icon, IconName, Sizable, WindowExt};
use gpui_kit::{
    AnyElement, Context, ElementId, Entity, EventEmitter, MouseButton, ScrollHandle, SharedString,
    Subscription, Window, div, prelude::*, px,
};
use islandcast_core::downloads_extras::{
    backup,
    commands::{Builtin, CommandPreferences},
    queue::{Job, QueueKind, State},
    torrent,
};
use islandcast_core::settings::tab::Tab;

use crate::downloads_extras::{Binding, Intent, Snapshot, Toggle};
use crate::form::{self, Row, metrics};

/// A feature page uses the app's shared read snapshot and emits requests for writes.
pub struct Page {
    tab: Tab,
    scroll: ScrollHandle,
    /// The one field every alias is typed in, and the command it is typed for.
    alias: Entity<InputState>,
    editing: Option<Binding>,
    _state: Subscription,
    _activation: Subscription,
    _alias_edited: Subscription,
}

impl EventEmitter<Intent> for Page {}

impl Page {
    /// Attaches one feature pane to the live runtime.
    pub fn new(tab: Tab, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let alias = cx.new(|cx| InputState::new(window, cx).placeholder("Add Alias"));
        // Return and leaving the field both store what was typed.
        let alias_edited =
            cx.subscribe_in(&alias, window, |page, _, event, window, cx| match event {
                InputEvent::PressEnter { .. } => {
                    page.commit_alias(cx);
                    window.blur(cx);
                }
                InputEvent::Blur => page.commit_alias(cx),
                _ => {}
            });
        Self {
            tab,
            scroll: ScrollHandle::new(),
            alias,
            editing: None,
            _alias_edited: alias_edited,
            _state: cx.observe_global::<Snapshot>(|_, cx| cx.notify()),
            _activation: cx.observe_window_activation(window, |_, window, cx| {
                if !window.is_window_active()
                    && cx
                        .try_global::<Snapshot>()
                        .is_some_and(|state| state.recording.is_some())
                {
                    cx.emit(Intent::StopRecording);
                }
            }),
        }
    }

    fn commit_alias(&mut self, cx: &mut Context<Self>) {
        if let Some(binding) = self.editing.take() {
            let value = self.alias.read(cx).value().to_string();
            cx.emit(Intent::Alias(binding, value));
            cx.notify();
        }
    }

    /// The alias in its well; a click turns the well into the field it is typed in.
    fn alias_field(
        &self,
        key: &str,
        binding: Binding,
        prefs: &CommandPreferences,
        cx: &Context<Self>,
    ) -> AnyElement {
        let well = form::field_well(true).id(SharedString::from(format!("{key}-alias")));
        if self.editing == Some(binding) {
            return well
                .child(form::alias_editor(&self.alias))
                .into_any_element();
        }
        let current = prefs.alias.clone();
        well.cursor_text()
            .child(form::alias_label(&current))
            .on_click(cx.listener(move |page, _, window, cx| {
                page.commit_alias(cx);
                page.editing = Some(binding);
                page.alias.update(cx, |input, cx| {
                    input.set_value(current.clone(), window, cx);
                    input.focus(window, cx);
                });
                cx.notify();
            }))
            .test_support()
            .into_any_element()
    }

    /// The hot key in its well: a click records one, and the mark that shows over a recorded
    /// one removes it.
    fn recorder(
        &self,
        key: &str,
        binding: Binding,
        prefs: &CommandPreferences,
        state: &Snapshot,
        cx: &Context<Self>,
    ) -> AnyElement {
        let listening = state.recording == Some(binding);
        let caps = prefs.chord().map(|chord| chord.keycaps());
        let group = SharedString::from(format!("{key}-recorder"));
        let clear = (caps.is_some() && !listening).then(|| {
            div()
                .id(SharedString::from(format!("{key}-clear")))
                .absolute()
                .right(px(metrics::ROW_PADDING / 2.0))
                .invisible()
                .rounded_full()
                .bg(cx.theme().popover)
                .group_hover(group.clone(), |style| style.visible())
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |_, _, _, cx| {
                        cx.stop_propagation();
                        cx.emit(Intent::ClearShortcut(binding));
                    }),
                )
                .child(
                    Icon::new(IconName::CircleX)
                        .xsmall()
                        .text_color(cx.theme().muted_foreground),
                )
                .test_support()
        });
        form::field_well(true)
            .id(SharedString::from(format!("{key}-shortcut")))
            .group(group)
            .relative()
            .justify_center()
            .cursor_pointer()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |_, _, _, cx| {
                    cx.stop_propagation();
                    cx.emit(Intent::Record(binding));
                }),
            )
            .child(form::recorder_label(caps.as_deref(), listening))
            .children(clear)
            .test_support()
            .into_any_element()
    }

    fn button(
        &self,
        id: impl Into<ElementId>,
        title: &str,
        action: Intent,
        cx: &Context<Self>,
    ) -> Button {
        Button::new(id)
            .label(title.to_owned())
            .small()
            .outline()
            .on_click(cx.listener(move |_, _, _, cx| cx.emit(action.clone())))
    }

    fn confirmation(
        &self,
        id: impl Into<ElementId>,
        button: &str,
        prompt: String,
        action: Intent,
        cx: &Context<Self>,
    ) -> Button {
        let this = cx.weak_entity();
        Button::new(id)
            .label(button.to_owned())
            .small()
            .outline()
            .on_click(move |_, window, cx| {
                let (this, prompt, action) = (this.clone(), prompt.clone(), action.clone());
                let button = button_label(&action);
                window.open_alert_dialog(cx, move |alert, _, _| {
                    let (this, action) = (this.clone(), action.clone());
                    alert
                        .confirm()
                        .title(prompt.clone())
                        .ok_text(button)
                        .ok_variant(ButtonVariant::Danger)
                        .cancel_text("Cancel")
                        .on_ok(move |_, _, cx| {
                            this.update(cx, |_, cx| cx.emit(action.clone())).ok();
                            true
                        })
                });
            })
    }

    fn switch(
        &self,
        label: &'static str,
        detail: &'static str,
        toggle: Toggle,
        (enabled, on): (bool, bool),
        cx: &Context<Self>,
    ) -> AnyElement {
        let this = cx.weak_entity();
        let mut row = Row::new(label).feature();
        if !detail.is_empty() {
            row = row.subtitle(detail);
        }
        row.trailing(
            form::switch(label, label, enabled, move |value, _, cx| {
                this.update(cx, |_, cx| cx.emit(Intent::Toggle(toggle, value)))
                    .ok();
            })
            .disabled(!on),
        )
        .build()
    }

    fn queues(&self, state: &Snapshot, cx: &Context<Self>) -> Vec<AnyElement> {
        let settings = &state.settings;
        let mut regular = vec![self.switch(
            "Downloads",
            "Download video, audio, transcripts and webpages from clipboard links.",
            Toggle::Downloads,
            (settings.downloads, true),
            cx,
        )];
        regular.push(form::gated(
            settings.downloads,
            self.switch(
                "Fast Downloads with aria2c",
                "Media downloads only, when aria2c is installed.",
                Toggle::Fast,
                (settings.fast_downloads, settings.downloads),
                cx,
            ),
        ));
        regular.extend(state.downloads.iter().map(|job| {
            form::gated(
                settings.downloads,
                self.job(QueueKind::Downloads, job, settings.downloads, cx),
            )
        }));
        let mut distill = Vec::new();
        distill.push(self.switch(
            "Distill Timestamps",
            "Approximate, one per chunk.",
            Toggle::Timestamps,
            (settings.timestamps, settings.distill),
            cx,
        ));
        let distills = settings.distill;
        let folder = settings.markdown_folder.as_ref();
        let mut row = Row::new("Markdown folder").subtitle(folder.map(|path| path.display().to_string())
                .unwrap_or_else(|| "Choose a folder to also save everything Distill makes there as a Markdown note.".into()));
        if folder.is_some() {
            row = row.trailing(
                self.button("clear-markdown", "Clear", Intent::ClearFolder, cx)
                    .disabled(!distills),
            );
        }
        distill.push(
            row.trailing(
                self.button("choose-markdown", "Choose…", Intent::ChooseFolder, cx)
                    .disabled(!distills),
            )
            .build(),
        );
        distill.push(
            Row::new("Distill queue")
                .subtitle(format!("{} waiting", state.distill.pending_count))
                .trailing(
                    self.button("run-distill", "Run Distill", Intent::ReleaseDistill, cx)
                        .disabled(!distills),
                )
                .build(),
        );
        if !state.distill.failures.is_empty() {
            let ids = &state.distill.failures;
            let mut row = Row::new(format!("{} failed", ids.len()));
            if let Some((reason, count)) = &state.distill.common_failure {
                row = row.subtitle(format!("{count} · {reason}"));
            }
            if state.distill.offer_dictation_settings {
                row = row.trailing(
                    self.transcription_button("distill-transcription")
                        .disabled(!distills),
                );
            }
            distill.push(
                row.trailing(
                    self.button(
                        "retry-distill",
                        "Try All Again",
                        Intent::Retry(QueueKind::Distill, ids.clone()),
                        cx,
                    )
                    .disabled(!distills),
                )
                .trailing(
                    self.confirmation(
                        "remove-failed-distill",
                        "Remove All",
                        format!("Remove {} failed links?", ids.len()),
                        Intent::RemoveFailed(ids.clone()),
                        cx,
                    )
                    .disabled(!distills),
                )
                .build(),
            );
        }
        if state.distill.rows.is_empty() {
            distill.push(Row::new("No links in the queue.").build());
        }
        distill.extend(
            state
                .distill
                .rows
                .iter()
                .map(|job| self.job(QueueKind::Distill, job, settings.distill, cx)),
        );
        let distill: Vec<_> = [self.switch(
            "Distill",
            "Save links and transcribe media into ~/Downloads/Distill/Raw.",
            Toggle::Distill,
            (settings.distill, true),
            cx,
        )]
        .into_iter()
        .chain(
            distill
                .into_iter()
                .map(|row| form::gated(settings.distill, row)),
        )
        .collect();
        let mut torrents = Vec::new();
        let tool = state
            .torrent_tool
            .as_ref()
            .map(|path| path.display().to_string());
        torrents.extend([
            Row::new("aria2c")
                .subtitle(tool.unwrap_or_else(|| {
                    "Torrents need aria2c. Install it with: brew install aria2".into()
                }))
                .build(),
            Row::new("Default torrent app")
                .subtitle(state.handlers.join(", "))
                .build(),
        ]);
        torrents.extend(
            state
                .torrents
                .iter()
                .map(|job| self.torrent(job, settings.torrents, cx)),
        );
        let mut torrents: Vec<_> = [self.switch("Torrents",
            "Default app for magnet links and .torrent files; downloads them to ~/Downloads with aria2c.",
            Toggle::Torrents, (settings.torrents, true), cx)]
        .into_iter()
        .chain(torrents.into_iter().map(|row| form::gated(settings.torrents, row)))
        .collect();
        if settings.offers_bonding() {
            torrents.push(self.switch("Use Wi-Fi and a plugged-in iPhone together",
                "Torrents and Fast Downloads use both while the iPhone shares Personal Hotspot over USB. This uses mobile data.",
                Toggle::Bonding, (settings.bonding, true), cx));
        }
        let mut sections = vec![
            form::section(None, regular),
            form::section(None, distill),
            form::section(None, torrents),
        ];
        if let Some(status) = &state.backup {
            let mut row = Row::new("Disable Automatic iPhone Backups")
                .subtitle("Stops Finder from automatically backing up an iPhone when it syncs.");
            if status.needs_confirmation {
                row = row
                    .trailing(self.button("cancel-backup", "Cancel", Intent::DismissBackup, cx))
                    .trailing(self.button(
                        "apply-backup",
                        "Disable Backups",
                        Intent::ConfirmBackup,
                        cx,
                    ));
            } else {
                let this = cx.weak_entity();
                row = row.trailing(form::switch(
                    "iphone-backup",
                    "Disable Automatic iPhone Backups",
                    status.toggle == backup::Toggle::On,
                    move |on, _, cx| {
                        this.update(cx, |_, cx| {
                            cx.emit(if on {
                                Intent::RequestBackup
                            } else {
                                Intent::DisableBackup
                            })
                        })
                        .ok();
                    },
                ));
            }
            sections.push(form::section(None, vec![row.build()]));
        }
        sections.extend(self.builtins(state, cx, "Commands", &Builtin::ALL[..9]));
        sections.push(self.speech(state, cx));
        sections
    }

    fn job(&self, queue: QueueKind, job: &Job, on: bool, cx: &Context<Self>) -> AnyElement {
        let key = format!("{queue:?}-{:?}", job.id);
        let note = match &job.state {
            State::Held(reason) => reason
                .clone()
                .unwrap_or_else(|| "Waiting for Distill".into()),
            State::Waiting => "Waiting".into(),
            State::Running(progress) => progress.detail.clone().unwrap_or_else(|| {
                progress
                    .percent()
                    .map_or_else(|| "Downloading".into(), |percent| format!("{percent}%"))
            }),
            State::Saved(_) => "Saved".into(),
            State::Failed(reason) => reason.clone(),
            State::Cancelled => "Cancelled".into(),
            State::Interrupted => "Interrupted".into(),
        };
        let mut row = Row::new(job.display_link().to_owned()).subtitle(note);
        if matches!(job.state, State::Held(Some(_))) {
            row = row.trailing(
                self.transcription_button(format!("{key}-speech"))
                    .disabled(!on),
            );
        }
        if job.state.failed() || matches!(job.state, State::Held(Some(_))) {
            row = row.trailing(
                self.button(
                    format!("{key}-retry"),
                    "Try Again",
                    Intent::Retry(queue, vec![job.id]),
                    cx,
                )
                .disabled(!on),
            );
        }
        if let State::Saved(path) = &job.state {
            row = row.trailing(
                self.button(
                    format!("{key}-reveal"),
                    "Show in Finder",
                    Intent::Reveal(path.clone()),
                    cx,
                )
                .disabled(!on),
            );
        }
        // Only Distill rows can be removed (Tinycast/Features/…/Downloads/UI/
        // DistillQueueView.swift:115); regular rows leave after a week on their own.
        if queue == QueueKind::Distill {
            row = row.trailing(
                self.button(
                    format!("{key}-remove"),
                    "Remove",
                    Intent::Remove(queue, job.id),
                    cx,
                )
                .disabled(!on),
            );
        }
        row.build()
    }

    fn torrent(&self, job: &torrent::Job, on: bool, cx: &Context<Self>) -> AnyElement {
        let id = job.id;
        let note = match &job.state {
            torrent::State::FindingPeers => "Finding peers".into(),
            torrent::State::Downloading => {
                let percent = job
                    .transferred
                    .saturating_mul(100)
                    .checked_div(job.total)
                    .unwrap_or_default();
                let eta = job
                    .eta()
                    .map_or(String::new(), |eta| format!(" · {eta}s left"));
                format!("Downloading · {percent}% · {} KB/s{eta}", job.speed / 1024)
            }
            torrent::State::Finished => "Finished".into(),
            torrent::State::Failed(reason) => reason.to_string(),
            torrent::State::Cancelled => "Cancelled".into(),
        };
        let mut row =
            Row::new(job.metadata.name.clone()).subtitle(if job.bonded && job.state.active() {
                format!("{note} · Wi-Fi + iPhone")
            } else {
                note
            });
        if let Some(path) = job.paths.first() {
            row = row.trailing(
                self.button(
                    format!("{id:?}-reveal"),
                    "Show in Finder",
                    Intent::Reveal(path.clone()),
                    cx,
                )
                .disabled(!on),
            );
        }
        if job.state.active() {
            row.trailing(
                self.button(
                    format!("{id:?}-cancel"),
                    "Cancel",
                    Intent::TorrentCancel(id),
                    cx,
                )
                .disabled(!on),
            )
            .build()
        } else {
            if job.state != torrent::State::Finished {
                row = row.trailing(
                    self.button(
                        format!("{id:?}-retry"),
                        "Try Again",
                        Intent::TorrentRetry(id),
                        cx,
                    )
                    .disabled(!on),
                );
            }
            row.trailing(
                self.button(
                    format!("{id:?}-dismiss"),
                    "Dismiss",
                    Intent::TorrentDismiss(id),
                    cx,
                )
                .disabled(!on),
            )
            .build()
        }
    }

    fn command(
        &self,
        title: &str,
        binding: Binding,
        prefs: &CommandPreferences,
        state: &Snapshot,
        on: bool,
        cx: &Context<Self>,
    ) -> Row {
        let key = format!("{binding:?}");
        let this = cx.weak_entity();
        // Alias, hot key, checkbox: the order of every list of commands.
        Row::new(title.to_owned())
            .trailing(self.alias_field(&key, binding, prefs, cx))
            .trailing(self.recorder(&key, binding, prefs, state, cx))
            .trailing(
                form::checkbox(
                    format!("{key}-shown"),
                    "Show in Launcher",
                    prefs.shown,
                    move |shown, _, cx| {
                        this.update(cx, |_, cx| cx.emit(Intent::Show(binding, shown)))
                            .ok();
                    },
                )
                .disabled(!on),
            )
    }

    /// The commands of the features that are on, under their heading; nothing while none is.
    fn builtins(
        &self,
        state: &Snapshot,
        cx: &Context<Self>,
        title: &str,
        commands: &[Builtin],
    ) -> Option<AnyElement> {
        let mut rows: Vec<_> = commands
            .iter()
            .map(|&command| {
                let on = command.enabled(&state.settings);
                let row = self
                    .command(
                        command.metadata().0,
                        Binding::Builtin(command),
                        &state.settings.command(command),
                        state,
                        on,
                        cx,
                    )
                    .build();
                form::gated(on, row)
            })
            .collect();
        if rows.is_empty() {
            return None;
        }
        if let Some(error) = &state.shortcut_error {
            rows.push(Row::new(error.clone()).build());
        }
        Some(form::section(Some(title), rows))
    }

    fn scripts(&self, state: &Snapshot, cx: &Context<Self>) -> Vec<AnyElement> {
        let mut rows = vec![self.switch("Enable custom commands",
            "Run as you in /bin/zsh, or the interpreter a #! line names. Use full executable paths.",
            Toggle::Scripts, (state.settings.scripts, true), cx)];
        let on = state.settings.scripts;
        let mut scripts = Vec::new();
        if state.scripts.is_empty() {
            scripts.push(Row::new("No custom commands yet.").build());
        }
        for script in &state.scripts {
            let id = script.id;
            let this = cx.weak_entity();
            scripts.push(
                self.command(
                    script.title().unwrap_or("Untitled Command"),
                    Binding::Script(id),
                    &script.draft.command,
                    state,
                    on,
                    cx,
                )
                .trailing(
                    form::switch(
                        format!("{id:?}-enabled"),
                        "Enable command",
                        script.draft.enabled,
                        move |enabled, _, cx| {
                            this.update(cx, |_, cx| cx.emit(Intent::EnableScript(id, enabled)))
                                .ok();
                        },
                    )
                    .disabled(!on),
                )
                .trailing(
                    self.button(format!("{id:?}-edit"), "Edit", Intent::EditScript(id), cx)
                        .disabled(!on),
                )
                .trailing(
                    self.confirmation(
                        format!("{id:?}-delete"),
                        "Delete",
                        "Delete this custom command?".into(),
                        Intent::DeleteScript(id),
                        cx,
                    )
                    .disabled(!on),
                )
                .build(),
            );
        }
        scripts.push(
            Row::new("Add Custom Command")
                .trailing(
                    self.button("new-script", "Add", Intent::NewScript, cx)
                        .disabled(!on),
                )
                .build(),
        );
        if let Some(error) = &state.shortcut_error {
            scripts.push(Row::new(error.clone()).build());
        }
        rows.extend(
            scripts
                .into_iter()
                .map(|row| form::gated(state.settings.scripts, row)),
        );
        vec![form::section(None, rows)]
    }

    fn transcription_button(&self, id: impl Into<ElementId>) -> Button {
        let scroll = self.scroll.clone();
        Button::new(id)
            .label("Transcription Model…")
            .small()
            .on_click(move |_, window, _| {
                scroll.set_offset(gpui_kit::point(px(0.0), -scroll.max_offset().y));
                window.refresh();
            })
    }

    fn speech(&self, state: &Snapshot, cx: &Context<Self>) -> AnyElement {
        let mut row = Row::new("Parakeet Ultra").subtitle(if state.model_installed {
            "Downloaded"
        } else {
            "Offline speech recognition"
        });
        if state.model_preparing || state.model_progress.is_some() {
            if let Some(fraction) = state
                .model_progress
                .and_then(|progress| progress.fraction())
            {
                row = row.trailing(
                    Progress::new("speech-progress")
                        .value((fraction * 100.0) as f32)
                        .w(px(metrics::FIELD_WIDTH)),
                );
            }
            row = row.trailing(self.button("cancel-speech", "Cancel", Intent::CancelModel, cx));
        } else if state.model_installed {
            row = row.trailing(self.confirmation(
                "remove-speech",
                "Remove",
                "Remove Parakeet Ultra?".into(),
                Intent::RemoveModel,
                cx,
            ));
        } else {
            row =
                row.trailing(self.button("download-speech", "Download", Intent::DownloadModel, cx));
        }
        form::section(Some("Transcription Model"), vec![row.build()])
    }
}

fn button_label(intent: &Intent) -> &'static str {
    match intent {
        Intent::DeleteScript(_) => "Delete",
        _ => "Remove",
    }
}

impl Render for Page {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let fallback = Snapshot::default();
        let state = cx.try_global::<Snapshot>().unwrap_or(&fallback);
        let sections = match self.tab {
            Tab::Downloads => self.queues(state, cx),
            Tab::SmallTools => [form::section(
                None,
                vec![self.switch(
                    "Small Tools",
                    "Passwords, short links, clean URLs and AirDrop.",
                    Toggle::SmallTools,
                    (state.settings.small_tools, true),
                    cx,
                )],
            )]
            .into_iter()
            .chain(self.builtins(state, cx, "Commands", &Builtin::SMALL_TOOLS))
            .chain([form::section(
                Some("Calculator"),
                vec![
                    self.command(
                        "Calculator History",
                        Binding::Builtin(Builtin::CalculatorHistory),
                        &state.settings.command(Builtin::CalculatorHistory),
                        state,
                        true,
                        cx,
                    )
                    .build(),
                ],
            )])
            .chain([form::section(
                Some("Timer"),
                vec![self.switch(
                    "Island Timer",
                    "A countdown on the island.",
                    Toggle::Timer,
                    (state.settings.timer, true),
                    cx,
                )],
            )])
            .chain(self.builtins(state, cx, "Timer Commands", &Builtin::TIMER))
            .collect(),
            Tab::ScriptCommands => self.scripts(state, cx),
            _ => Vec::new(),
        };
        let recording = state.recording.is_some();
        div()
            .size_full()
            // A click anywhere else ends a recording, then goes on to what it landed on.
            .when(recording, |body| {
                body.on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|_, _, _, cx| cx.emit(Intent::StopRecording)),
                )
            })
            .child(form::page(self.tab.slug(), &self.scroll, sections))
    }
}

/// The exchange-rate row the General page shows in its Calculator section.
pub struct ExchangeRates;

impl EventEmitter<Intent> for ExchangeRates {}

impl Render for ExchangeRates {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        Row::new("Exchange rates")
            .trailing(
                Button::new("refresh-rates")
                    .label("Refresh")
                    .small()
                    .outline()
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(Intent::RefreshRates))),
            )
            .build()
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use gpui_kit::test::TestWindowExt;
    use gpui_kit::{TestAppContext, WindowOptions};

    use super::*;

    const HISTORY: Binding = Binding::Builtin(Builtin::CalculatorHistory);

    #[gpui_kit::test]
    fn a_click_elsewhere_on_the_page_ends_a_recording(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        cx.update(|cx| {
            cx.set_global(Snapshot {
                recording: Some(HISTORY),
                ..Snapshot::default()
            })
        });
        let (window, page) = cx
            .update(|cx| {
                gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                    cx.new(|cx| Page::new(Tab::SmallTools, window, cx))
                })
            })
            .expect("the window opens");
        let intents = Rc::new(RefCell::new(Vec::new()));
        cx.update(|cx| {
            let seen = intents.clone();
            cx.subscribe(&page, move |_, intent: &Intent, _| {
                seen.borrow_mut().push(format!("{intent:?}"));
            })
            .detach();
        });
        let click = |cx: &mut TestAppContext, id: &'static str| {
            cx.update_window(window, |_, window, cx| {
                window.render_frame(cx);
                window.click(id, cx);
            })
            .expect("the window is open");
        };

        // The recorder's own well starts a recording and does not end it.
        click(cx, "Builtin(CalculatorHistory)-shortcut");
        assert_eq!(
            intents.take(),
            ["Record(Builtin(CalculatorHistory))".to_owned()]
        );

        click(cx, "Builtin(CalculatorHistory)-shown");
        let seen = intents.take();
        assert_eq!(seen.first().map(String::as_str), Some("StopRecording"));
    }
}
