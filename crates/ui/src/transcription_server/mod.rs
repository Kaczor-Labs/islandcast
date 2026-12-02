// Ported from the Tinycast fork, Tinycast/Features/DictationSharing/Settings/DictationSharingSection.swift,
// commit fa0347111a49e004c6fe2ea2f0491eb41c5d1b1b, AGPL-3.0-or-later.

use gpui_kit::base::Disableable;
use gpui_kit::component::button::Button;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{Sizable, WindowExt};
use gpui_kit::{
    AnyElement, ClipboardItem, Context, Entity, EventEmitter, ScrollHandle, Subscription, Window,
    prelude::*, px,
};
use islandcast_core::transcription_server::Preferences;

use crate::form::{self, Row};

const SHARE: &str = "Share local transcription with other apps";

#[derive(Debug, Default)]
pub struct Snapshot {
    pub preferences: Preferences,
    pub listening: bool,
    pub feedback: Option<String>,
}

#[derive(Clone, Copy, Debug)]
pub enum Intent {
    Enable(bool),
    Port(u16),
    CopyToken,
    RegenerateToken,
}

pub struct Page {
    snapshot: Snapshot,
    port: Entity<InputState>,
    scroll: ScrollHandle,
    _port_edits: Subscription,
}

impl EventEmitter<Intent> for Page {}

impl Page {
    pub fn new(snapshot: Snapshot, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let port = cx.new(|cx| {
            InputState::new(window, cx).default_value(snapshot.preferences.port.to_string())
        });
        let port_edits = cx.subscribe_in(&port, window, |page, _, event, _, cx| {
            if !page.snapshot.preferences.enabled {
                return;
            }
            match event {
                InputEvent::PressEnter { .. } => page.apply_port(cx),
                InputEvent::Change => cx.notify(),
                _ => {}
            }
        });
        Self {
            snapshot,
            port,
            scroll: ScrollHandle::new(),
            _port_edits: port_edits,
        }
    }

    pub fn set_snapshot(&mut self, snapshot: Snapshot, cx: &mut Context<Self>) {
        self.snapshot = snapshot;
        cx.notify();
    }

    fn pending_port(&self, cx: &Context<Self>) -> Option<u16> {
        Preferences::parse_port(&self.port.read(cx).value())
    }

    fn apply_port(&self, cx: &mut Context<Self>) {
        if !self.snapshot.preferences.enabled {
            return;
        }
        if let Some(port) = self
            .pending_port(cx)
            .filter(|port| *port != self.snapshot.preferences.port)
        {
            cx.emit(Intent::Port(port));
        }
    }

    fn connection_rows(&self, cx: &Context<Self>) -> [AnyElement; 3] {
        let enabled = self.snapshot.preferences.enabled;
        let live = enabled && self.snapshot.listening;
        let pending = self.pending_port(cx);
        let mut port = Row::new("Port");
        if pending.is_none() {
            port = port.subtitle("Enter a port from 1024 to 65535.");
        }
        let url = self.snapshot.preferences.base_url();
        [
            port.trailing(Input::new(&self.port).id("transcription-server-port").aria_label("Port").disabled(!enabled).small().w(px(88.0)))
                .trailing(Button::new("apply-transcription-port").label("Apply").small().outline()
                    .disabled(!enabled || pending.is_none_or(|port| port == self.snapshot.preferences.port))
                    .on_click(cx.listener(|page, _, _, cx| page.apply_port(cx))))
                .build(),
            Row::new("Base URL").subtitle(url.clone())
                .trailing(Button::new("copy-transcription-url").label("Copy URL").small().outline()
                    .disabled(!enabled)
                    .on_click(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(url.clone()))))
                .build(),
            Row::new("Token").subtitle("Send it as a Bearer token.")
                .trailing(Button::new("copy-transcription-token").label("Copy Token").small().outline()
                    .disabled(!live)
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(Intent::CopyToken))))
                .trailing(Button::new("regenerate-transcription-token").label("Regenerate Token").small().outline()
                    .disabled(!live)
                    .on_click(cx.listener(|_, _, window, cx| {
                        let page = cx.weak_entity();
                        window.open_alert_dialog(cx, move |dialog, _, _| {
                            let page = page.clone();
                            dialog
                                .title("Regenerate the token?")
                                .child("Apps using the current token stop working until you give them the new one.")
                                .ok_text("Regenerate Token")
                                .cancel_text("Cancel")
                                .on_ok(move |_, _, cx| {
                                    page.update(cx, |_, cx| cx.emit(Intent::RegenerateToken)).ok();
                                    true
                                })
                        });
                    })))
                .build(),
        ]
    }
}

impl Render for Page {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let enabled = self.snapshot.preferences.enabled;
        let mut rows = vec![
            Row::new(SHARE)
                .subtitle("Apps on this Mac can send audio to Parakeet Ultra.")
                .feature()
                .trailing(form::switch("share-local-transcription", SHARE, enabled, {
                    let page = cx.entity();
                    move |enabled, _, cx| page.update(cx, |_, cx| cx.emit(Intent::Enable(enabled)))
                }))
                .build(),
        ];
        rows.extend(
            self.connection_rows(cx)
                .map(|row| form::gated(enabled, row)),
        );
        if enabled && self.snapshot.listening {
            rows.push(Row::new("Listening on this Mac only").build());
        }
        if let Some(message) = &self.snapshot.feedback {
            rows.push(Row::new(message.clone()).build());
        }
        form::page(
            "transcription-settings",
            &self.scroll,
            vec![form::section(None, rows)],
        )
    }
}
