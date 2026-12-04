// Ported from Tinycast, Tinycast/Features/HotKeys/Model/HotKeyAction.swift and
// Tinycast/Features/HotKeys/Service/ShortcutCaptureSession.swift,
// ea30b309809b1337a7716c4239a28a119d831fc5, AGPL-3.0-or-later.

use std::rc::Rc;

use gpui_kit::App;
use islandcast_core::chord::{self, Capture};
use islandcast_core::launcher::command::Command;
use islandcast_core::text_items::{quicklinks, snippets};
use islandcast_mac::text_items::{ShortcutRegistration, TextTarget};
use islandcast_ui::text_items::{Item, ItemAction, Request, Screen};

use super::{Event, LINKS, ReturnTo, Runtime, SNIPPETS, activation::LinkSource};
use crate::Island;

#[derive(Clone, PartialEq, Eq)]
pub(super) enum HotKey {
    Link(quicklinks::Id),
    Snippet(snippets::Id),
    Command(Command),
}

impl HotKey {
    pub(super) fn item(item: Item) -> Self {
        match item {
            Item::Link(row) => Self::Link(row.id),
            Item::Snippet(row) => Self::Snippet(row.id),
        }
    }

    fn key(&self) -> String {
        match self {
            Self::Link(id) => format!("quicklink:{}", id.as_str()),
            Self::Snippet(id) => format!("snippet:{}", id.path().display()),
            Self::Command(command) => command.id().into(),
        }
    }
}

impl Runtime {
    fn shows(&self, binding: &HotKey, island: &Island, cx: &App) -> bool {
        match binding {
            HotKey::Link(id) => self
                .pending
                .borrow()
                .as_ref()
                .is_some_and(|pending| pending.is_link(id)),
            HotKey::Command(command) => {
                let Some(Request::Browse(kind)) = super::command_request(*command) else {
                    return false;
                };
                // Only the screen on top counts (Tinycast/Palette/PaletteCoordinator.swift:65-68).
                let launcher = island.view.read(cx);
                self.page.borrow().as_ref().is_some_and(|page| {
                    launcher.page_on_top()
                        && launcher.shows_page(page.entity_id())
                        && page.read(cx).browsing() == Some(kind)
                })
            }
            HotKey::Snippet(_) => false,
        }
    }

    pub(super) fn fire(self: &Rc<Self>, binding: HotKey, cx: &mut App) {
        let island = self.island();
        let visible = island
            .as_ref()
            .is_some_and(|island| island.launcher.is_visible());
        // A second press closes what the first opened: a Quicklink's argument prompt
        // (Tinycast/Features/Quicklinks/UI/QuicklinkCoordinator.swift:85) or a library search
        // (Tinycast/Palette/PaletteCoordinator.swift:65-68).
        if visible
            && island
                .as_ref()
                .is_some_and(|island| self.shows(&binding, island, cx))
        {
            self.cancel();
            return self.hide(cx);
        }
        self.cancel();
        self.return_to.set(if visible {
            ReturnTo::Root
        } else {
            ReturnTo::External
        });
        self.browser.set(None);
        if !visible {
            self.target.replace(TextTarget::frontmost().ok());
        }
        match binding {
            HotKey::Link(id) => self.start_link(
                id,
                LinkSource::Shortcut,
                quicklinks::Handler::Configured,
                cx,
            ),
            HotKey::Snippet(id) => self.start_snippet(id, ItemAction::Paste, None, cx),
            HotKey::Command(command) => {
                if let Some(request) = super::command_request(command) {
                    self.handle(request, cx);
                }
            }
        }
    }

    fn saved_shortcuts(&self) -> Vec<(HotKey, quicklinks::Shortcut)> {
        let links = self.links.borrow();
        let mut bindings = links
            .as_ref()
            .ok()
            .and_then(|library| library.shortcuts().ok())
            .unwrap_or_default()
            .into_iter()
            .map(|(id, shortcut)| (HotKey::Link(id), shortcut))
            .collect::<Vec<_>>();
        let link_enabled = links
            .as_ref()
            .ok()
            .and_then(|links| links.preferences().ok())
            .is_some_and(|preferences| preferences.enabled);
        let snippet_enabled = self.snippets_enabled() == islandcast_core::text_items::Enabled::On;
        let saved = self.saved_shortcuts.borrow();
        let Ok(saved) = saved.as_ref() else {
            return bindings;
        };
        let commands = LINKS
            .into_iter()
            .filter(|_| link_enabled)
            .chain(SNIPPETS.into_iter().filter(|_| snippet_enabled));
        let snapshot = self.snapshot.borrow();
        let snippets = snapshot
            .records
            .iter()
            .filter(|row| snippet_enabled && row.draft.enabled)
            .map(|row| HotKey::Snippet(row.id.clone()));
        bindings.extend(
            commands
                .map(HotKey::Command)
                .chain(snippets)
                .filter_map(|binding| {
                    saved
                        .get(&binding.key())
                        .map(|shortcut| (binding, shortcut))
                }),
        );
        bindings
    }

    pub(super) fn sync_shortcuts(&self) {
        if self.capture.borrow().is_some() {
            return;
        }
        let bindings = self.saved_shortcuts();
        let mut registrations = self.shortcuts.borrow_mut();
        registrations.retain(|(binding, shortcut, _)| {
            bindings
                .iter()
                .any(|(id, key)| id == binding && key == shortcut)
        });
        for (binding, shortcut) in bindings {
            if registrations
                .iter()
                .any(|(registered, _, _)| binding == *registered)
            {
                continue;
            }
            let events = self.events.clone();
            let pressed = binding.clone();
            match ShortcutRegistration::register(shortcut, move || {
                let _ = events.try_send(Event::Shortcut(pressed.clone()));
            }) {
                Ok(registration) => registrations.push((binding, shortcut, registration)),
                Err(error) => {
                    eprintln!("Islandcast could not register a text item shortcut: {error}")
                }
            }
        }
    }

    pub(super) fn record(self: &Rc<Self>, binding: HotKey, cx: &mut App) {
        self.stop_capture();
        let Some(island) = self.island() else { return };
        self.present(
            Screen::Notice(
                "Record Shortcut".into(),
                "Press a shortcut, Delete to clear, or Escape to cancel.".into(),
                None,
            ),
            cx,
        );
        self.shortcuts.borrow_mut().clear();
        let _ = islandcast_mac::set_launcher_shortcut(None);

        let runtime = Rc::downgrade(self);
        let executor = cx.foreground_executor().clone();
        let app = cx.to_async();
        let capture = islandcast_mac::KeyCapture::start(move |key| {
            let action = chord::capture(key);
            if action != Capture::Ignore {
                let (runtime, binding, app) = (runtime.clone(), binding.clone(), app.clone());
                executor
                    .spawn(async move {
                        app.update(|cx| {
                            let Some(runtime) = runtime.upgrade() else {
                                return;
                            };
                            if runtime.capture.borrow().is_none() {
                                return;
                            }
                            runtime.stop_capture();
                            let result = match action {
                                Capture::Clear => runtime.save_shortcut(&binding, None),
                                Capture::Bind(key) => runtime.save_shortcut(
                                    &binding,
                                    Some(quicklinks::Shortcut {
                                        key_code: key.key_code,
                                        control: key.modifiers.control,
                                        option: key.modifiers.option,
                                        shift: key.modifiers.shift,
                                        command: key.modifiers.command,
                                    }),
                                ),
                                Capture::Cancel | Capture::Ignore => Ok(()),
                            };
                            runtime.publish(cx);
                            match result {
                                Ok(()) => runtime.leave(cx),
                                Err(error) => runtime.error(error, cx),
                            }
                        });
                    })
                    .detach();
            }
            true
        });
        if capture.is_none() {
            island.register_shortcut();
            self.sync_shortcuts();
            self.error("macOS did not start the shortcut recorder.", cx);
        }
        self.capture.replace(capture);
    }

    fn save_shortcut(
        &self,
        binding: &HotKey,
        shortcut: Option<quicklinks::Shortcut>,
    ) -> Result<(), String> {
        if let Some(shortcut) = shortcut {
            if self
                .saved_shortcuts()
                .iter()
                .any(|(id, chord)| id != binding && *chord == shortcut)
            {
                return Err("That shortcut is already in use.".into());
            }
            if self
                .saved_shortcuts()
                .iter()
                .any(|(id, chord)| id == binding && *chord == shortcut)
            {
                return Ok(());
            }
            ShortcutRegistration::register(shortcut, || {}).map_err(|error| error.to_string())?;
        }
        match binding {
            HotKey::Link(id) => self
                .edit_links(|links| {
                    let mut bindings = links.find(id)?.bindings;
                    bindings.shortcut = shortcut;
                    links.set_bindings(id, bindings)
                })
                .map(|_| ()),
            _ => {
                let mut saved = self.saved_shortcuts.borrow_mut();
                let saved = saved.as_mut().map_err(|error| error.clone())?;
                let mut next = saved.clone();
                next.set(binding.key(), shortcut);
                next.save(&self.data).map_err(|error| error.to_string())?;
                *saved = next;
                Ok(())
            }
        }
    }

    pub(super) fn stop_capture(&self) {
        if self.capture.take().is_some()
            && let Some(island) = self.island()
        {
            island.register_shortcut();
            self.sync_shortcuts();
        }
    }
}
