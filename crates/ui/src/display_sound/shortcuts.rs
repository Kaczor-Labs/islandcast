// Ported from Tinycast, ShortcutRecorder.swift and LauncherItemsTable.swift,
// fa0347111, AGPL-3.0-or-later.

use std::collections::HashMap;

use gpui_kit::component::{
    Sizable,
    button::{Button, ButtonVariants},
};
use gpui_kit::{
    AnyElement, App, Context, Entity, EventEmitter, Global, SharedString, div, prelude::*, px,
};
use islandcast_core::{
    chord::Chord,
    launcher::{index::Entry, system_action::SystemAction},
};

use crate::{
    form::{field_well, metrics, recorder_key_caps, text},
    theme::{self, font},
};

#[derive(Clone, Copy, Debug)]
pub enum Record {
    Begin(SystemAction),
    Cancel,
}

#[derive(Default)]
pub struct Shortcuts {
    chords: HashMap<SystemAction, Chord>,
    recording: Option<SystemAction>,
    failed: Option<SystemAction>,
}

impl EventEmitter<Record> for Shortcuts {}

struct Installed(Entity<Shortcuts>);
impl Global for Installed {}

impl Shortcuts {
    pub fn install(cx: &mut App) -> Entity<Self> {
        let entity = cx.new(|_| Self::default());
        cx.set_global(Installed(entity.clone()));
        entity
    }

    pub fn set_chords(&mut self, chords: HashMap<SystemAction, Chord>, cx: &mut Context<Self>) {
        self.chords = chords;
        cx.notify();
    }

    pub fn set_recording(&mut self, action: Option<SystemAction>, cx: &mut Context<Self>) {
        self.recording = action;
        self.failed = None;
        cx.notify();
    }

    pub fn refused(&mut self, action: SystemAction, cx: &mut Context<Self>) {
        self.failed = Some(action);
        cx.notify();
    }
}

pub(crate) fn cancel(cx: &mut App) {
    if let Some(view) = cx.try_global::<Installed>().map(|global| global.0.clone()) {
        view.update(cx, |view, cx| {
            if view.recording.is_some() {
                cx.emit(Record::Cancel);
            }
        });
    }
}

pub(crate) fn field(entry: &Entry, visible: bool, cx: &App) -> Option<AnyElement> {
    let action = SystemAction::for_entry_id(&entry.id)?;
    let entity = cx.try_global::<Installed>()?.0.clone();
    let state = entity.read(cx);
    let recording = state.recording == Some(action);
    let failed = state.failed == Some(action);
    let keys = state.chords.get(&action).map(|chord| chord.keycaps());
    let label = if recording {
        "Press keys"
    } else if failed {
        "Shortcut unavailable"
    } else {
        "Record Hotkey"
    };
    let content = match keys {
        Some(keys) if !recording && !failed => recorder_key_caps(&keys).into_any_element(),
        _ => text(label, font::KEY_CAP, theme::text_secondary()).into_any_element(),
    };
    let well = field_well(true);
    // A click anywhere else ends the recording, as
    // Tinycast/Features/HotKeys/Service/ShortcutCaptureSession.swift:105 does.
    let well = if recording {
        let entity = entity.clone();
        well.on_mouse_down_out(move |_, _, cx| {
            entity.update(cx, |view, cx| {
                if view.recording.take().is_some() {
                    cx.emit(Record::Cancel);
                    cx.notify();
                }
            });
        })
    } else {
        well
    };
    let button = Button::new(SharedString::from(format!(
        "display-sound-shortcut-{}",
        action.id()
    )))
    .ghost()
    .small()
    .w_full()
    .h_full()
    .px(px(0.0))
    .child(div().w_full().child(content))
    .on_click(move |_, _, cx| {
        entity.update(cx, |_, cx| {
            cx.emit(if recording {
                Record::Cancel
            } else {
                Record::Begin(action)
            });
        });
    })
    .accessibility_label(SharedString::from(format!(
        "{} for {}",
        label,
        action.name()
    )));
    Some(
        well.opacity(if visible {
            1.0
        } else {
            metrics::DISABLED_OPACITY
        })
        .child(button)
        .into_any_element(),
    )
}
