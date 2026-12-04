// Ported from Tinycast (https://github.com/abue-ammar/tinycast), commit
// ea30b309809b1337a7716c4239a28a119d831fc5,
// Tinycast/Features/Backup/Settings/BackupSettingsView.swift and `SettingsInfoRow` of
// Tinycast/DesignSystem/SettingsComponents.swift. AGPL-3.0-or-later.
//
// Changed in the port: a backup is everything Islandcast keeps, so there is no list of categories
// to tick and no import from another launcher, and "Not Included" names what Islandcast leaves
// out, which is not what the source leaves out.

//! The Backup page: export everything, see what is left out, restore a backup.

use gpui_kit::component::alert::Alert;
use gpui_kit::component::button::ButtonVariants;
use gpui_kit::component::button::{Button, ButtonVariant};
use gpui_kit::component::{Disableable, IconName, Sizable, WindowExt};
use gpui_kit::{AnyElement, Context, EventEmitter, ScrollHandle, SharedString, Window, prelude::*};
use islandcast_core::IconTint;

use crate::form::{self, Row, metrics};
use crate::images::Images;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Export,
    ChooseFile,
    Restore,
}

#[derive(Clone)]
pub enum Status {
    Success(SharedString),
    Failure(SharedString),
}

/// Something a backup leaves out, and why.
struct Exclusion {
    id: &'static str,
    title: &'static str,
    symbol: &'static str,
    tint: IconTint,
    detail: &'static str,
}

const EXCLUSIONS: [Exclusion; 3] = [
    Exclusion {
        id: "backup-excluded-files",
        title: "Files Outside Islandcast",
        symbol: "folder.fill",
        tint: IconTint::Blue,
        detail: "Downloads and files linked from clipboard history stay where they are.",
    },
    Exclusion {
        id: "backup-excluded-caches",
        title: "Caches",
        symbol: "archivebox.fill",
        tint: IconTint::Gray,
        detail: "Islandcast rebuilds its thumbnails and download caches on demand.",
    },
    Exclusion {
        id: "backup-excluded-permissions",
        title: "macOS Permissions",
        symbol: "lock.fill",
        tint: IconTint::Gray,
        detail: "macOS manages permissions on each Mac.",
    },
];

pub struct Backup {
    images: Images,
    scroll: ScrollHandle,
    busy: Option<Action>,
    preview: Option<(SharedString, usize)>,
    status: Option<Status>,
}

impl EventEmitter<Action> for Backup {}

impl Backup {
    #[must_use]
    pub fn new(status: Option<Status>, images: Images) -> Self {
        Self {
            images,
            scroll: ScrollHandle::new(),
            busy: None,
            preview: None,
            status,
        }
    }

    /// A row of "Not Included": the reason is behind its info button, as in the source.
    fn exclusion_row(&mut self, exclusion: &Exclusion) -> AnyElement {
        Row::new(exclusion.title)
            .icon(
                self.images
                    .tile(exclusion.symbol, exclusion.tint, metrics::ROW_ICON),
            )
            .height(metrics::TABLE_ROW_HEIGHT - 1.0)
            .trailing(
                Button::new(exclusion.id)
                    .icon(IconName::Info)
                    .ghost()
                    .xsmall()
                    .tooltip(exclusion.detail)
                    .accessibility_label(exclusion.detail),
            )
            .build()
    }

    pub fn prepared(&mut self, filename: SharedString, files: usize) {
        self.preview = Some((filename, files));
    }

    pub fn clear_preview(&mut self) {
        self.preview = None;
    }

    pub fn finish(&mut self, status: Option<Status>, cx: &mut Context<Self>) {
        self.busy = None;
        self.status = status;
        cx.notify();
    }

    fn begin(&mut self, action: Action, cx: &mut Context<Self>) {
        if self.busy.is_none() {
            self.busy = Some(action);
            self.status = None;
            cx.emit(action);
            cx.notify();
        }
    }

    fn confirm_restore(&self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((filename, _)) = &self.preview else {
            return;
        };
        let title = format!("Restore “{filename}”?");
        let view = cx.weak_entity();
        window.open_alert_dialog(cx, move |dialog, _, _| {
            let view = view.clone();
            dialog
                .confirm()
                .title(title.clone())
                .description(
                    "Islandcast will restart and replace its current settings and feature data with this backup.",
                )
                .ok_text("Restore and Restart")
                .ok_variant(ButtonVariant::Danger)
                .on_ok(move |_, _, cx| {
                    let _ = view.update(cx, |view, cx| view.begin(Action::Restore, cx));
                    true
                })
        });
    }
}

impl Render for Backup {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let busy = self.busy.is_some();
        let export = Row::new("Export Backup")
            .subtitle("Settings and feature data as one .islandcast file.")
            .trailing(
                Button::new("backup-export")
                    .small()
                    .label(if self.busy == Some(Action::Export) {
                        "Exporting…"
                    } else {
                        "Export…"
                    })
                    .disabled(busy)
                    .on_click(cx.listener(|view, _, _, cx| view.begin(Action::Export, cx))),
            );
        let subtitle = self.preview.as_ref().map_or_else(
            || "A .islandcast file exported from Islandcast.".into(),
            |(filename, _)| filename.clone(),
        );
        let choose = Row::new("Backup File").subtitle(subtitle).trailing(
            Button::new("backup-choose")
                .small()
                .label(if self.busy == Some(Action::ChooseFile) {
                    "Checking…"
                } else {
                    "Choose…"
                })
                .disabled(busy)
                .on_click(cx.listener(|view, _, _, cx| view.begin(Action::ChooseFile, cx))),
        );
        let mut restore = vec![choose.build()];
        if let Some((_, files)) = &self.preview {
            let subtitle = if *files == 1 {
                "1 file in this backup".to_owned()
            } else {
                format!("{files} files in this backup")
            };
            restore.push(
                Row::new("Restore")
                    .subtitle(subtitle)
                    .trailing(
                        Button::new("backup-restore")
                            .small()
                            .label(if self.busy == Some(Action::Restore) {
                                "Preparing…"
                            } else {
                                "Restore…"
                            })
                            .disabled(busy)
                            .on_click(
                                cx.listener(|view, _, window, cx| view.confirm_restore(window, cx)),
                            ),
                    )
                    .build(),
            );
        }
        let excluded = EXCLUSIONS
            .iter()
            .map(|exclusion| self.exclusion_row(exclusion))
            .collect();
        let mut sections = vec![
            form::section(Some("Export"), vec![export.build()]),
            form::section(Some("Not Included"), excluded),
            form::section(Some("Restore"), restore),
        ];
        if let Some(status) = &self.status {
            sections.push(
                match status {
                    Status::Success(message) => Alert::success("backup-status", message.clone()),
                    Status::Failure(message) => Alert::error("backup-status", message.clone()),
                }
                .into_any_element(),
            );
        }
        form::page("settings-backup", &self.scroll, sections)
    }
}
