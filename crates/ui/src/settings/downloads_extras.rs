// Ported from Tinycast, Tinycast/Features/Calculator/UI/CalculatorCoordinator.swift
// and Tinycast/Features/CustomCommands/Settings/CommandsSettingsView.swift,
// commit ea30b309809b1337a7716c4239a28a119d831fc5, AGPL-3.0-or-later.
// Download and Small Tools controls follow the feature commands' reference presentation.

//! Grouped Settings pages for the download extras.

use gpui_kit::component::button::{Button, ButtonVariant};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::progress::Progress;
use gpui_kit::component::{Sizable, WindowExt};
use gpui_kit::{
    AnyElement, Context, ElementId, Entity, EventEmitter, ScrollHandle, Subscription, Window, div,
    prelude::*, px,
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
    alias: Option<(Binding, Entity<InputState>)>,
    _state: Subscription,
    _activation: Subscription,
}

impl EventEmitter<Intent> for Page {}

impl Page {
    /// Attaches one feature pane to the live runtime.
    pub fn new(tab: Tab, window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self {
            tab,
            scroll: ScrollHandle::new(),
            alias: None,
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
        enabled: bool,
        cx: &Context<Self>,
    ) -> AnyElement {
        let this = cx.weak_entity();
        let mut row = Row::new(label).feature();
        if !detail.is_empty() {
            row = row.subtitle(detail);
        }
        row.trailing(form::switch(label, label, enabled, move |value, _, cx| {
            this.update(cx, |_, cx| cx.emit(Intent::Toggle(toggle, value)))
                .ok();
        }))
        .build()
    }

    fn queues(&self, state: &Snapshot, cx: &Context<Self>) -> Vec<AnyElement> {
        let settings = &state.settings;
        let mut regular = vec![self.switch(
            "Downloads",
            "Download video, audio, transcripts and webpages from clipboard links.",
            Toggle::Downloads,
            settings.downloads,
            cx,
        )];
        if settings.downloads {
            regular.push(self.switch(
                "Fast Downloads with aria2c",
                "Media downloads only, when aria2c is installed.",
                Toggle::Fast,
                settings.fast_downloads,
                cx,
            ));
            regular.extend(
                state
                    .downloads
                    .iter()
                    .map(|job| self.job(QueueKind::Downloads, job, cx)),
            );
        }
        let mut distill = vec![self.switch(
            "Distill",
            "Save links and transcribe media into ~/Downloads/Distill/Raw.",
            Toggle::Distill,
            settings.distill,
            cx,
        )];
        if settings.distill {
            distill.push(self.switch(
                "Distill Timestamps",
                "Approximate, one per chunk.",
                Toggle::Timestamps,
                settings.timestamps,
                cx,
            ));
            let folder = settings.markdown_folder.as_ref();
            let mut row = Row::new("Markdown folder").subtitle(folder.map(|path| path.display().to_string())
                .unwrap_or_else(|| "Choose a folder to also save everything Distill makes there as a Markdown note.".into()));
            if folder.is_some() {
                row = row.trailing(self.button("clear-markdown", "Clear", Intent::ClearFolder, cx));
            }
            distill.push(
                row.trailing(self.button("choose-markdown", "Choose…", Intent::ChooseFolder, cx))
                    .build(),
            );
            distill.push(
                Row::new("Distill queue")
                    .subtitle(format!("{} waiting", state.distill.pending_count))
                    .trailing(self.button("run-distill", "Run Distill", Intent::ReleaseDistill, cx))
                    .build(),
            );
            if !state.distill.failures.is_empty() {
                let ids = &state.distill.failures;
                let mut row = Row::new(format!("{} failed", ids.len()));
                if let Some((reason, count)) = &state.distill.common_failure {
                    row = row.subtitle(format!("{count} · {reason}"));
                }
                if state.distill.offer_dictation_settings {
                    row = row.trailing(self.button(
                        "distill-dictation",
                        "Open Dictation Settings",
                        Intent::OpenSpeech,
                        cx,
                    ));
                }
                distill.push(
                    row.trailing(self.button(
                        "retry-distill",
                        "Try All Again",
                        Intent::Retry(QueueKind::Distill, ids.clone()),
                        cx,
                    ))
                    .trailing(self.confirmation(
                        "remove-failed-distill",
                        "Remove All",
                        format!("Remove {} failed links?", ids.len()),
                        Intent::RemoveFailed(ids.clone()),
                        cx,
                    ))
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
                    .map(|job| self.job(QueueKind::Distill, job, cx)),
            );
        }
        let mut torrents = vec![self.switch("Torrents",
            "Default app for magnet links and .torrent files; downloads them to ~/Downloads with aria2c.",
            Toggle::Torrents, settings.torrents, cx)];
        if settings.torrents {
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
            torrents.extend(state.torrents.iter().map(|job| self.torrent(job, cx)));
        }
        if settings.offers_bonding() {
            torrents.push(self.switch("Use Wi-Fi and a plugged-in iPhone together",
                "Torrents and Fast Downloads use both while the iPhone shares Personal Hotspot over USB. This uses mobile data.",
                Toggle::Bonding, settings.bonding, cx));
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
        sections.push(self.builtins(state, cx, &Builtin::ALL[..9]));
        sections
    }

    fn job(&self, queue: QueueKind, job: &Job, cx: &Context<Self>) -> AnyElement {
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
            row = row.trailing(self.button(
                format!("{key}-speech"),
                "Open Dictation Settings",
                Intent::OpenSpeech,
                cx,
            ));
        }
        if job.state.failed() || matches!(job.state, State::Held(Some(_))) {
            row = row.trailing(self.button(
                format!("{key}-retry"),
                "Try Again",
                Intent::Retry(queue, vec![job.id]),
                cx,
            ));
        }
        if let State::Saved(path) = &job.state {
            row = row.trailing(self.button(
                format!("{key}-reveal"),
                "Show in Finder",
                Intent::Reveal(path.clone()),
                cx,
            ));
        }
        row.trailing(self.button(
            format!("{key}-remove"),
            "Remove",
            Intent::Remove(queue, job.id),
            cx,
        ))
        .build()
    }

    fn torrent(&self, job: &torrent::Job, cx: &Context<Self>) -> AnyElement {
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
            row = row.trailing(self.button(
                format!("{id:?}-reveal"),
                "Show in Finder",
                Intent::Reveal(path.clone()),
                cx,
            ));
        }
        if job.state.active() {
            row.trailing(self.button(
                format!("{id:?}-cancel"),
                "Cancel",
                Intent::TorrentCancel(id),
                cx,
            ))
            .build()
        } else {
            if job.state != torrent::State::Finished {
                row = row.trailing(self.button(
                    format!("{id:?}-retry"),
                    "Try Again",
                    Intent::TorrentRetry(id),
                    cx,
                ));
            }
            row.trailing(self.button(
                format!("{id:?}-dismiss"),
                "Dismiss",
                Intent::TorrentDismiss(id),
                cx,
            ))
            .build()
        }
    }

    fn command(
        &self,
        title: &str,
        binding: Binding,
        prefs: &CommandPreferences,
        state: &Snapshot,
        cx: &Context<Self>,
    ) -> Row {
        let key = format!("{binding:?}");
        let mut row = Row::new(title.to_owned());
        if let Some((target, field)) = &self.alias
            && *target == binding
        {
            let field = field.clone();
            row = row
                .trailing(Input::new(&field).w(px(metrics::FIELD_WIDTH)))
                .trailing(
                    Button::new(format!("{key}-save-alias"))
                        .label("Save")
                        .small()
                        .on_click(cx.listener(move |page, _, _, cx| {
                            let value = field.read(cx).value().to_string();
                            page.alias = None;
                            cx.emit(Intent::Alias(binding, value));
                            cx.notify();
                        })),
                );
        } else {
            let current = prefs.alias.clone();
            let label = if current.is_empty() {
                "Alias".into()
            } else {
                current.clone()
            };
            row = row.trailing(
                Button::new(format!("{key}-alias"))
                    .label(label)
                    .small()
                    .outline()
                    .on_click(cx.listener(move |page, _, window, cx| {
                        let current = current.clone();
                        let field = cx.new(|cx| InputState::new(window, cx).placeholder("Alias"));
                        field.update(cx, |input, cx| {
                            input.set_value(current, window, cx);
                            input.focus(window, cx);
                        });
                        page.alias = Some((binding, field));
                        cx.notify();
                    })),
            );
        }
        let chord = prefs.chord();
        let shortcut = if state.recording == Some(binding) {
            "Waiting for a shortcut…".into()
        } else {
            chord.map_or("Record Hotkey".into(), |chord| chord.keycaps().join(""))
        };
        let this = cx.weak_entity();
        row = row
            .trailing(self.button(
                format!("{key}-shortcut"),
                &shortcut,
                Intent::Record(binding),
                cx,
            ))
            .trailing(form::checkbox(
                format!("{key}-shown"),
                "Show in Launcher",
                prefs.shown,
                move |shown, _, cx| {
                    this.update(cx, |_, cx| cx.emit(Intent::Show(binding, shown)))
                        .ok();
                },
            ));
        if chord.is_some() {
            row = row.trailing(self.button(
                format!("{key}-clear"),
                "Clear",
                Intent::ClearShortcut(binding),
                cx,
            ));
        }
        row
    }

    fn builtins(&self, state: &Snapshot, cx: &Context<Self>, commands: &[Builtin]) -> AnyElement {
        let mut rows: Vec<_> = commands
            .iter()
            .filter(|command| command.enabled(&state.settings))
            .map(|&command| {
                self.command(
                    command.metadata().0,
                    Binding::Builtin(command),
                    &state.settings.command(command),
                    state,
                    cx,
                )
                .build()
            })
            .collect();
        if let Some(error) = &state.shortcut_error {
            rows.push(Row::new(error.clone()).build());
        }
        form::section(Some("Commands"), rows)
    }

    fn scripts(&self, state: &Snapshot, cx: &Context<Self>) -> Vec<AnyElement> {
        let mut rows = vec![self.switch("Enable custom commands",
            "Run as you in /bin/zsh, or the interpreter a #! line names. Use full executable paths.",
            Toggle::Scripts, state.settings.scripts, cx)];
        if state.settings.scripts {
            if state.scripts.is_empty() {
                rows.push(Row::new("No custom commands yet.").build());
            }
            for script in &state.scripts {
                let id = script.id;
                let this = cx.weak_entity();
                rows.push(
                    self.command(
                        script.title().unwrap_or("Untitled Command"),
                        Binding::Script(id),
                        &script.draft.command,
                        state,
                        cx,
                    )
                    .trailing(form::switch(
                        format!("{id:?}-enabled"),
                        "Enable command",
                        script.draft.enabled,
                        move |enabled, _, cx| {
                            this.update(cx, |_, cx| cx.emit(Intent::EnableScript(id, enabled)))
                                .ok();
                        },
                    ))
                    .trailing(self.button(
                        format!("{id:?}-edit"),
                        "Edit",
                        Intent::EditScript(id),
                        cx,
                    ))
                    .trailing(self.confirmation(
                        format!("{id:?}-delete"),
                        "Delete",
                        "Delete this custom command?".into(),
                        Intent::DeleteScript(id),
                        cx,
                    ))
                    .build(),
                );
            }
            rows.push(
                Row::new("Add Custom Command")
                    .trailing(self.button("new-script", "Add", Intent::NewScript, cx))
                    .build(),
            );
            if let Some(error) = &state.shortcut_error {
                rows.push(Row::new(error.clone()).build());
            }
        }
        vec![form::section(None, rows)]
    }

    fn speech(&self, state: &Snapshot, cx: &Context<Self>) -> Vec<AnyElement> {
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
        vec![form::section(Some("Model"), vec![row.build()])]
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
            Tab::SmallTools => vec![
                form::section(
                    None,
                    vec![self.switch(
                        "Small Tools",
                        "Passwords, short links and AirDrop.",
                        Toggle::SmallTools,
                        state.settings.small_tools,
                        cx,
                    )],
                ),
                self.builtins(state, cx, &Builtin::ALL[9..12]),
                form::section(
                    Some("Calculator"),
                    vec![
                        self.command(
                            "Calculator History",
                            Binding::Builtin(Builtin::CalculatorHistory),
                            &state.settings.command(Builtin::CalculatorHistory),
                            state,
                            cx,
                        )
                        .build(),
                    ],
                ),
            ],
            Tab::ScriptCommands => self.scripts(state, cx),
            Tab::Dictation => self.speech(state, cx),
            _ => Vec::new(),
        };
        div()
            .size_full()
            .child(form::page(self.tab.slug(), &self.scroll, sections))
    }
}

/// Number convention selector embedded in the General page.
pub struct Numbers {
    select: Entity<gpui_kit::component::select::SelectState<Vec<gpui_kit::SharedString>>>,
    labels: Vec<gpui_kit::SharedString>,
    english: bool,
    _subscriptions: [Subscription; 2],
}

impl EventEmitter<Intent> for Numbers {}

fn number_labels(state: Option<&Snapshot>) -> Vec<gpui_kit::SharedString> {
    use islandcast_core::downloads_extras::inline::NumberFormat;

    const SAMPLE: &str = "1,234,567.89";
    let system = state.map_or(NumberFormat::ENGLISH, |state| state.system_number_format);
    vec![
        format!("System ({})", system.localized(SAMPLE)).into(),
        format!("English ({SAMPLE})").into(),
    ]
}

impl Numbers {
    /// Retains the picker while the system formatting or the saved choice changes.
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        use gpui_kit::component::{
            IndexPath,
            select::{SelectEvent, SelectState},
        };

        let state = cx.try_global::<Snapshot>();
        let labels = number_labels(state);
        let english = state.is_some_and(|state| state.settings.english_numbers);
        let select = cx.new(|cx| {
            SelectState::new(
                labels.clone(),
                Some(IndexPath::new(usize::from(english))),
                window,
                cx,
            )
        });
        let picked = cx.subscribe(
            &select,
            |view, _, event: &SelectEvent<Vec<gpui_kit::SharedString>>, cx| {
                if let SelectEvent::Confirm(Some(label)) = event {
                    cx.emit(Intent::Toggle(
                        Toggle::EnglishNumbers,
                        view.labels.get(1) == Some(label),
                    ));
                }
            },
        );
        let changed = cx.observe_global_in::<Snapshot>(window, |view, window, cx| {
            let state = cx.try_global::<Snapshot>();
            let labels = number_labels(state);
            let english = state.is_some_and(|state| state.settings.english_numbers);
            if view.english != english || view.labels != labels {
                view.select.update(cx, |select, cx| {
                    if view.labels != labels {
                        select.set_items(labels.clone(), window, cx);
                    }
                    select.set_selected_index(
                        Some(IndexPath::new(usize::from(english))),
                        window,
                        cx,
                    );
                });
                view.english = english;
                view.labels = labels;
                cx.notify();
            }
        });
        Self {
            select,
            labels,
            english,
            _subscriptions: [picked, changed],
        }
    }
}

impl Render for Numbers {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        use gpui_kit::component::select::Select;

        let numbers = Row::new("Number format")
            .subtitle("With a decimal comma, use ; to separate arguments.")
            .trailing(
                Select::new(&self.select)
                    .id("calculator-number-format")
                    .accessibility_label("Number format")
                    .small()
                    .w(px(224.0)),
            )
            .build();
        let rates = Row::new("Exchange rates")
            .trailing(
                Button::new("refresh-rates")
                    .label("Refresh")
                    .small()
                    .outline()
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(Intent::RefreshRates))),
            )
            .build();
        form::section(Some("Calculator"), vec![numbers, rates])
    }
}
