//! Queue, speech and command surfaces for the launcher and Settings.

mod panel;
pub use panel::{Panel, Screen};

use std::path::PathBuf;
use std::sync::Arc;

use gpui_kit::Global;
use islandcast_core::downloads_extras::{
    backup,
    commands::{Builtin, Settings},
    inline::{HistoryEntry, NumberFormat},
    queue::{DistillList, Job, JobId, QueueKind},
    scripts::{self, Draft},
    speech::ModelProgress,
    torrent,
};

/// An editable switch shared by the Settings and launcher screens.
#[derive(Clone, Copy, Debug)]
pub enum Toggle {
    Downloads,
    Fast,
    Distill,
    Timestamps,
    Torrents,
    Bonding,
    SmallTools,
    Scripts,
    EnglishNumbers,
    Timer,
}

/// One command's alias, visibility and shortcut.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Binding {
    Builtin(Builtin),
    Script(scripts::Id),
}

/// A change requested by the user.
#[derive(Clone, Debug)]
pub enum Intent {
    Toggle(Toggle, bool),
    ChooseFolder,
    ClearFolder,
    ReleaseDistill,
    Remove(QueueKind, JobId),
    Retry(QueueKind, Vec<JobId>),
    RemoveFailed(Vec<JobId>),
    Reveal(PathBuf),
    TorrentCancel(torrent::Id),
    TorrentRetry(torrent::Id),
    TorrentDismiss(torrent::Id),
    Record(Binding),
    StopRecording,
    ClearShortcut(Binding),
    Show(Binding, bool),
    Alias(Binding, String),
    NewScript,
    EditScript(scripts::Id),
    SaveScript(Option<scripts::Id>, Draft),
    EnableScript(scripts::Id, bool),
    DeleteScript(scripts::Id),
    RunScript(scripts::Id),
    SubmitScript(scripts::Id, Vec<String>),
    StopScript(scripts::Id),
    DownloadModel,
    CancelModel,
    RemoveModel,
    RefreshRates,
    RequestBackup,
    ConfirmBackup,
    DismissBackup,
    DisableBackup,
    ClosePanel,
    /// A history answer went to the clipboard.
    CopiedHistory,
}

/// The view's current state. Workers never write directly to it.
#[derive(Clone, Debug, Default)]
pub struct Snapshot {
    pub settings: Settings,
    pub downloads: Vec<Job>,
    pub distill: DistillList,
    pub torrents: Vec<torrent::Job>,
    pub torrent_tool: Option<PathBuf>,
    pub handlers: Vec<String>,
    pub scripts: Vec<scripts::Row>,
    pub script_output: Vec<(scripts::Id, bool, Option<Arc<str>>)>,
    pub history: Vec<HistoryEntry>,
    pub number_format: NumberFormat,
    pub system_number_format: NumberFormat,
    pub model_installed: bool,
    pub model_progress: Option<ModelProgress>,
    pub model_preparing: bool,
    pub recording: Option<Binding>,
    pub shortcut_error: Option<String>,
    pub backup: Option<backup::Status>,
}

impl Global for Snapshot {}

/// A one-line download result or progress mark for the resting island.
#[derive(Clone, Debug, PartialEq)]
pub struct IslandActivity {
    pub text: String,
    pub fraction: Option<f64>,
    pub failure: bool,
    pub reveal: Option<PathBuf>,
}

pub(crate) fn island_activity(activity: &IslandActivity) -> gpui_kit::Div {
    use crate::{form::text, theme};
    use gpui_kit::{div, prelude::*, px};

    let label = activity.fraction.map_or_else(
        || activity.text.clone(),
        |fraction| format!("{} · {:.0}%", activity.text, fraction * 100.0),
    );
    let text_color = if activity.failure {
        theme::destructive()
    } else {
        theme::text_primary()
    };
    div()
        .relative()
        .flex()
        .items_center()
        .size_full()
        .overflow_hidden()
        .rounded_full()
        .children(activity.fraction.map(|fraction| {
            div()
                .absolute()
                .left_0()
                .top_0()
                .h_full()
                .w(gpui_kit::relative(fraction.clamp(0.0, 1.0) as f32))
                .bg(theme::selection())
        }))
        .child(
            text(label, theme::font::BAR, text_color)
                .relative()
                .px(px(theme::spacing::MD))
                .overflow_hidden()
                .text_ellipsis(),
        )
}
