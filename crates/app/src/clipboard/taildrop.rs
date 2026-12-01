// Ported from Tinycast fa0347111a49e004c6fe2ea2f0491eb41c5d1b1b (AGPL-3.0-or-later).
// Taildrop/TaildropAddon.swift and Taildrop/Service/TaildropModule.swift.

use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use gpui_kit::{App, AppContext, Entity};
use islandcast_core::Rect;
use islandcast_core::chord::Chord;
use islandcast_core::island::notice::{self as island_notice, Notice as IslandNotice};
use islandcast_core::taildrop::{self, Device, Failure, Message, Preferences, Progress};
use islandcast_mac::taildrop::Live;
use islandcast_mac::{ActionShortcut, Panel};
use islandcast_ui::taildrop::{Cancel, Notice, SIZE, notice_height};

use super::{CLIPBOARD, Clipboard, Origin};
use crate::{Island, images, later_hide, panel_options};

type Listing = Result<Vec<Device>, Failure>;

struct NoticePanel {
    panel: Panel,
    view: Entity<Notice>,
}

struct Send {
    cancel: Arc<AtomicBool>,
    quiet: bool,
    done: async_channel::Receiver<()>,
}

#[derive(Default)]
pub(super) struct Taildrop {
    enabled: bool,
    listing: Option<Listing>,
    listing_job: Option<Arc<AtomicBool>>,
    send: Option<Send>,
    hotkeys: BTreeMap<String, (Chord, ActionShortcut)>,
    notice: Option<NoticePanel>,
    message: Option<Message>,
    notice_turn: u64,
}

impl Taildrop {
    pub(super) fn stop(&mut self) {
        self.enabled = false;
        self.listing = None;
        if let Some(job) = self.listing_job.take() {
            job.store(true, Ordering::Release);
        }
        if let Some(send) = &mut self.send {
            send.quiet = true;
            send.cancel.store(true, Ordering::Release);
        }
        self.hotkeys.clear();
    }

    pub(super) fn pending_send(&self) -> Option<async_channel::Receiver<()>> {
        self.send.as_ref().map(|send| send.done.clone())
    }

    pub(super) fn pause_hotkeys(&mut self) {
        self.hotkeys.clear();
    }

    fn cancel(&self) {
        if let Some(send) = &self.send {
            send.cancel.store(true, Ordering::Release);
        }
    }

    /// Puts the notice under the open launcher, else the Settings window, else the pill, while
    /// it `shows`; hides it otherwise.
    pub(super) fn place(
        &self,
        island: &Island,
        pill: Option<Rect>,
        launcher: Option<Rect>,
        shows: bool,
    ) {
        let Some(notice) = &self.notice else { return };
        let frame = self.message.as_ref().filter(|_| shows).and_then(|message| {
            let settings = island.settings.native.visible_frame();
            let anchor = island_notice::anchor(pill, launcher, settings)?;
            Some(island_notice::under(
                anchor,
                f64::from(SIZE.0),
                f64::from(notice_height(message)),
            ))
        });
        notice.panel.place(frame);
    }
}

impl Clipboard {
    pub(super) fn settle_taildrop(self: &Rc<Self>, preferences: &Preferences, cx: &mut App) {
        let changed = {
            let mut feature = self.taildrop.borrow_mut();
            let changed = feature.enabled != preferences.enabled;
            if changed {
                if preferences.enabled {
                    feature.enabled = true;
                } else {
                    feature.stop();
                }
            }
            changed
        };
        if changed || preferences.enabled {
            self.publish_taildrop(preferences, cx);
        }
        if changed {
            if preferences.enabled {
                self.refresh_taildrop(false, cx);
            } else {
                self.taildrop_notice(None, cx);
            }
        }
    }

    fn publish_taildrop(self: &Rc<Self>, preferences: &Preferences, cx: &mut App) {
        let mut feature = self.taildrop.borrow_mut();
        let entries = taildrop::entries(feature.listing.as_ref());
        let devices = feature
            .listing
            .as_ref()
            .and_then(|listing| listing.as_ref().ok())
            .cloned()
            .unwrap_or_default();
        let mut refused = BTreeSet::new();
        if self.capture.borrow().is_none() {
            feature.hotkeys.retain(|id, (chord, _)| {
                devices.iter().any(|device| device.id() == id)
                    && preferences.commands.get(id).and_then(|p| p.shortcut) == Some(*chord)
            });
            for device in &devices {
                let id = device.id();
                let Some(chord) = preferences.commands.get(id).and_then(|p| p.shortcut) else {
                    continue;
                };
                if feature.hotkeys.contains_key(id) {
                    continue;
                }
                let command = id.to_owned();
                let weak = Rc::downgrade(self);
                match ActionShortcut::register(chord, move || {
                    if let Some(clipboard) = weak.upgrade() {
                        let command = command.clone();
                        clipboard.later(move |clipboard, cx| {
                            clipboard.run_taildrop(&command, Origin::Shortcut, cx);
                        });
                    }
                }) {
                    Ok(binding) => {
                        feature.hotkeys.insert(id.to_owned(), (chord, binding));
                    }
                    Err(_) => {
                        refused.insert(id.to_owned());
                    }
                }
            }
        }
        drop(feature);

        self.island.view.update(cx, |view, cx| {
            let palette = view.palette_mut();
            palette
                .index
                .replace_commands(taildrop::owns_command, entries);
            for (id, command) in &preferences.commands {
                palette.aliases.set_alias(&command.alias, id);
                palette
                    .visibility
                    .set_item_visible(command.show_in_launcher, id);
            }
            palette.replace_hotkey_caps(
                taildrop::owns_command,
                devices.iter().filter_map(|device| {
                    let chord = preferences.commands.get(device.id())?.shortcut?;
                    Some((device.id().to_owned(), chord.keycaps()))
                }),
            );
            cx.notify();
        });
        self.pages[1].update(cx, |page, cx| {
            page.set_taildrop_devices(devices, refused, cx)
        });
    }

    fn refresh_taildrop(self: &Rc<Self>, reporting: bool, cx: &mut App) {
        let job = Arc::new(AtomicBool::new(false));
        {
            let mut feature = self.taildrop.borrow_mut();
            if !feature.enabled {
                return;
            }
            if let Some(old) = feature.listing_job.replace(job.clone()) {
                old.store(true, Ordering::Release);
            }
        }
        let worker = job.clone();
        let task = cx.background_spawn(async move { taildrop::devices(&Live(&worker)) });
        let clipboard = self.clone();
        cx.spawn(async move |cx| {
            let result = task.await;
            cx.update(|cx| {
                let mut feature = clipboard.taildrop.borrow_mut();
                if !feature
                    .listing_job
                    .as_ref()
                    .is_some_and(|current| Arc::ptr_eq(current, &job))
                {
                    return;
                }
                feature.listing_job = None;
                let message = (reporting && feature.send.is_none()).then(|| match &result {
                    Ok(_) => Message::Success("Taildrop is ready."),
                    Err(error) => Message::Error(error.to_string()),
                });
                let changed = feature.listing.as_ref() != Some(&result);
                if changed {
                    feature.listing = Some(result);
                }
                drop(feature);
                if changed {
                    clipboard.publish_taildrop(&clipboard.settings().taildrop, cx);
                }
                if let Some(message) = message {
                    clipboard.taildrop_notice(Some(message), cx);
                }
            });
        })
        .detach();
    }

    pub(super) fn run_taildrop(self: &Rc<Self>, id: &str, origin: Origin, cx: &mut App) {
        let mut feature = self.taildrop.borrow_mut();
        if !feature.enabled || feature.send.is_some() {
            return;
        }
        if id == taildrop::STATUS_ID {
            drop(feature);
            if origin == Origin::Launcher {
                later_hide(&self.island, cx);
            }
            self.refresh_taildrop(true, cx);
            return;
        }
        let Some(device) = feature
            .listing
            .as_ref()
            .and_then(|listing| listing.as_ref().ok())
            .and_then(|devices| devices.iter().find(|device| device.id() == id))
            .cloned()
        else {
            return;
        };
        let cancel = Arc::new(AtomicBool::new(false));
        let (finished, done) = async_channel::bounded(1);
        feature.send = Some(Send {
            cancel: cancel.clone(),
            quiet: false,
            done,
        });
        drop(feature);

        if origin == Origin::Launcher {
            later_hide(&self.island, cx);
        }
        let name = device.name().to_owned();
        self.taildrop_notice(Some(Message::Sending(Progress::sending(&name, 0, 1))), cx);

        let (progress, steps) = async_channel::unbounded();
        let task = cx.background_spawn(async move {
            let result = taildrop::send(device.id(), &Live(&cancel), |done, total| {
                if total > 1 {
                    let _ = progress.try_send(Progress::sending(&name, done, total));
                }
            });
            drop(finished);
            result
        });
        let clipboard = self.clone();
        cx.spawn(async move |cx| {
            while let Ok(progress) = steps.recv().await {
                cx.update(|cx| {
                    let show = clipboard
                        .taildrop
                        .borrow()
                        .send
                        .as_ref()
                        .is_some_and(|send| !send.quiet && !send.cancel.load(Ordering::Acquire));
                    if show {
                        clipboard.taildrop_notice(Some(Message::Sending(progress)), cx);
                    }
                });
            }
            let result = task.await;
            cx.update(|cx| {
                let send = clipboard.taildrop.borrow_mut().send.take();
                if send.is_none_or(|send| send.quiet) {
                    return;
                }
                let message = match result {
                    Ok(_) => Message::Success("Sent"),
                    Err(Failure::Cancelled) => Message::Cancelled,
                    Err(error) => {
                        clipboard.refresh_taildrop(false, cx);
                        Message::Error(error.to_string())
                    }
                };
                clipboard.taildrop_notice(Some(message), cx);
            });
        })
        .detach();
    }

    fn taildrop_notice(self: &Rc<Self>, message: Option<Message>, cx: &mut App) {
        let mut feature = self.taildrop.borrow_mut();
        if feature.notice.is_none() && message.is_some() {
            feature.notice = open_notice(self, cx);
        }
        let dwell = message.as_ref().and_then(Message::dwell);
        feature.message = message;
        if let Some(notice) = &feature.notice {
            notice
                .view
                .update(cx, |view, cx| view.set(feature.message.clone(), cx));
        }
        let up = feature.message.is_some();
        feature.notice_turn = feature.notice_turn.wrapping_add(1);
        let turn = feature.notice_turn;
        drop(feature);
        let mut notices = self.notices.borrow_mut();
        if up {
            let now = self.notice_clock(cx);
            notices.post(IslandNotice::Taildrop, None, now);
        } else {
            notices.end(IslandNotice::Taildrop);
        }
        drop(notices);
        self.place_notices(cx);
        if let Some(dwell) = dwell {
            let weak = Rc::downgrade(self);
            cx.spawn(async move |cx| {
                cx.background_executor().timer(dwell).await;
                if let Some(clipboard) = weak.upgrade()
                    && clipboard.taildrop.borrow().notice_turn == turn
                {
                    cx.update(|cx| clipboard.taildrop_notice(None, cx));
                }
            })
            .detach();
        }
    }
}

fn open_notice(clipboard: &Rc<Clipboard>, cx: &mut App) -> Option<NoticePanel> {
    let mut view = None;
    let window = cx
        .open_window(
            panel_options(f64::from(SIZE.0), f64::from(SIZE.1)),
            |_, cx| {
                let notice = cx.new(|_| Notice::new(images()));
                view = Some(notice.clone());
                notice
            },
        )
        .ok()?;
    let panel = window
        .update(cx, |_, window, _| Panel::adopt_pill(window))
        .ok()??;
    let view = view?;
    let weak = Rc::downgrade(clipboard);
    cx.subscribe(&view, move |_, _: &Cancel, _| {
        if let Some(clipboard) = weak.upgrade() {
            clipboard.taildrop.borrow().cancel();
        }
    })
    .detach();
    Some(NoticePanel { panel, view })
}

pub(crate) fn launcher_opened(cx: &mut App) {
    if let Some(clipboard) = CLIPBOARD.with(|slot| slot.borrow().clone()) {
        clipboard.refresh_taildrop(false, cx);
    }
}

pub(crate) fn place_notice(cx: &impl AppContext) {
    if let Some(clipboard) = CLIPBOARD.with(|slot| slot.borrow().clone()) {
        clipboard.place_notices(cx);
    }
}
