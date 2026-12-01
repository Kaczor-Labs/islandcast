// Ported from Tinycast, Tinycast/Features/{Quicklinks/UI/QuicklinkCoordinator,Snippets/UI/SnippetCoordinator}.swift,
// ea30b309809b1337a7716c4239a28a119d831fc5, AGPL-3.0-or-later.

use std::collections::HashSet;
use std::io::{self, Write as _};
use std::path::Path;
use std::rc::Rc;

use gpui_kit::{App, AppContext, PathPromptOptions};
use islandcast_core::text_items::{Enabled, quicklinks, snippets};
use islandcast_mac::text_items::{MacLinks, TextTarget};
use islandcast_ui::text_items::{Item, ItemAction, LibraryKind, Request, Screen};

use super::{Confirmation, ReturnTo, Runtime, activation::LinkSource, epoch, shortcuts::HotKey};

impl Runtime {
    pub(super) fn handle(self: &Rc<Self>, request: Request, cx: &mut App) {
        if let Some(island) = self.island()
            && island.settings.native.is_key()
        {
            let tab = island.settings.view.read(cx).tab();
            let kind = if tab == islandcast_core::settings::tab::Tab::Snippets {
                LibraryKind::Snippets
            } else {
                LibraryKind::Quicklinks
            };
            self.return_to.set(ReturnTo::Settings(kind));
        }
        let result = match request {
            Request::Back => {
                self.stop_capture();
                self.cancel();
                self.leave(cx);
                Ok(())
            }
            Request::Browse(kind) => {
                self.browse(kind, cx);
                Ok(())
            }
            Request::Create(kind) => {
                self.remember_browser();
                let screen = match kind {
                    LibraryKind::Quicklinks => Screen::EditLink(None),
                    LibraryKind::Snippets => Screen::EditSnippet(None),
                };
                self.present(screen, cx);
                Ok(())
            }
            Request::CreateSnippetFromSelection => {
                // Read through Accessibility, never with a copy
                // (Tinycast/Features/Snippets/UI/SnippetCoordinator.swift:136-140).
                let selection = self
                    .current_target()
                    .and_then(|target| target.selection().ok().flatten())
                    .unwrap_or_default();
                self.remember_browser();
                self.present(Screen::CreateSnippet(selection), cx);
                Ok(())
            }
            Request::Item(item, action) => self.item(item, action, cx),
            Request::OpenBrowserLink(id, handler, arguments) => {
                self.remember_browser();
                self.start_link_with_arguments(id, LinkSource::Browser, handler, arguments, cx);
                Ok(())
            }
            Request::RecordCommand(command) => {
                self.record(HotKey::Command(command), cx);
                Ok(())
            }
            Request::CommandVisibility(command, visible) => {
                self.edit_palette(cx, |palette| {
                    palette.visibility.set_item_visible(visible, command.id())
                });
                Ok(())
            }
            Request::Alias(key, alias) => {
                if let Some(id) = self
                    .library
                    .read(cx)
                    .links
                    .iter()
                    .find_map(|row| match row {
                        Item::Link(row) if format!("quicklink:{}", row.id.as_str()) == key => {
                            Some(row.id.clone())
                        }
                        _ => None,
                    })
                {
                    self.edit_links(|links| {
                        let mut bindings = links.find(&id)?.bindings;
                        bindings.alias = (!alias.trim().is_empty()).then_some(alias);
                        links.set_bindings(&id, bindings)
                    })
                    .map(|_| self.publish(cx))
                } else {
                    self.edit_palette(cx, |palette| palette.aliases.set_alias(&alias, &key));
                    Ok(())
                }
            }
            Request::SaveLink(id, draft) => {
                let message = if id.is_some() {
                    "Quicklink saved"
                } else {
                    "Quicklink created"
                };
                let saved = self.edit_links(|links| match id {
                    Some(id) => links.edit(&id, &draft, epoch()),
                    None => links.create(&draft, epoch()),
                });
                if saved.is_ok() {
                    self.publish(cx);
                    self.leave(cx);
                    self.feedback(message.into(), cx);
                }
                saved.map(|_| ())
            }
            Request::SaveSnippet(original, draft) => {
                let message = if original.is_some() {
                    "Snippet saved"
                } else {
                    "Snippet created"
                };
                let saved = self.edit_snippets(|snippets| match original {
                    Some(original) => snippets.edit(&original, &draft),
                    None => snippets.create(&draft),
                });
                if saved.is_ok() {
                    self.reload_snippets();
                    self.publish(cx);
                    self.leave(cx);
                    self.feedback(message.into(), cx);
                }
                saved.map(|_| ())
            }
            Request::Submit(arguments) => {
                self.resume(arguments, cx);
                Ok(())
            }
            Request::Confirm => self.confirm(cx),
            Request::LinkEnabled(value) => {
                self.link_preferences(|settings| settings.enabled = value, cx)
            }
            Request::LinkRoot(value) => {
                self.link_preferences(|settings| settings.show_in_launcher = value, cx)
            }
            Request::PassSelection(value) => {
                self.link_preferences(|settings| settings.pass_selected_text = value, cx)
            }
            Request::ConfirmDelete(value) => {
                self.link_preferences(|settings| settings.confirm_browser_delete = value, cx)
            }
            Request::NewWindow(value) => {
                self.link_preferences(|settings| settings.new_window = value, cx)
            }
            Request::SnippetsEnabled(true) => {
                self.ask(
                    Confirmation::EnableSnippets,
                    "Enable snippets?",
                    "Keyword expansion requires the Accessibility permission. Keystrokes stay on this Mac.",
                    "Continue",
                    cx,
                );
                Ok(())
            }
            Request::SnippetsEnabled(false) => {
                self.snippet_preferences(|settings| settings.enabled = false, false, cx)
            }
            Request::SnippetsRoot(value) => {
                self.snippet_preferences(|settings| settings.show_in_launcher = value, false, cx)
            }
            Request::CopyByDefault(value) => {
                self.snippet_preferences(|settings| settings.copy_by_default = value, false, cx)
            }
            Request::Accessibility => {
                islandcast_mac::open_url(
                    "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility",
                );
                self.sync_listener(cx);
                self.publish(cx);
                Ok(())
            }
            Request::Import => {
                self.choose(false, cx);
                Ok(())
            }
            Request::Export => {
                self.export(cx);
                Ok(())
            }
            Request::ChooseFolder => {
                self.choose(true, cx);
                Ok(())
            }
            Request::DefaultFolder => {
                self.snippet_preferences(|settings| settings.folder = None, true, cx)
            }
            Request::RevealFolder => {
                cx.open_with_system(&self.library.read(cx).snippet_folder);
                Ok(())
            }
            Request::Reload => {
                self.open_snippets();
                self.sync_listener(cx);
                self.publish(cx);
                Ok(())
            }
            Request::Settings(kind) => {
                self.return_to.set(ReturnTo::Settings(kind));
                self.leave(cx);
                Ok(())
            }
        };
        if let Err(error) = result {
            self.error(error, cx);
        }
    }

    fn item(self: &Rc<Self>, item: Item, action: ItemAction, cx: &mut App) -> Result<(), String> {
        self.remember_browser();
        match action {
            ItemAction::Edit => {
                self.present(
                    match item {
                        Item::Link(row) => Screen::EditLink(Some(row)),
                        Item::Snippet(row) => Screen::EditSnippet(Some(row)),
                    },
                    cx,
                );
            }
            ItemAction::Delete => {
                let always = matches!(self.return_to.get(), ReturnTo::Settings(_))
                    || matches!(item, Item::Snippet(_));
                if always || self.library.read(cx).quicklinks.confirm_browser_delete {
                    let title = format!("Delete “{}”?", item.name());
                    self.ask(
                        Confirmation::Delete(item),
                        &title,
                        "This action cannot be undone.",
                        "Delete",
                        cx,
                    );
                } else {
                    self.delete(item, cx)?;
                    self.publish(cx);
                }
            }
            ItemAction::Copy
            | ItemAction::Open
            | ItemAction::DefaultHandler
            | ItemAction::Paste => match item {
                Item::Link(row) if matches!(action, ItemAction::Copy) => {
                    let links = self.links.borrow();
                    links
                        .as_ref()
                        .map_err(Clone::clone)?
                        .copy(&row.id, &MacLinks)
                        .map_err(|error| error.to_string())?;
                    self.hide(cx);
                    self.feedback("Link copied".into(), cx);
                }
                Item::Link(row) => self.start_link(
                    row.id,
                    LinkSource::Browser,
                    if matches!(action, ItemAction::DefaultHandler) {
                        quicklinks::Handler::SystemDefault
                    } else {
                        quicklinks::Handler::Configured
                    },
                    cx,
                ),
                Item::Snippet(row) => self.start_snippet(row.id, action, None, cx),
            },
            ItemAction::Pin => {
                match item {
                    Item::Link(row) => {
                        let mut draft = row.draft;
                        draft.pinned = !draft.pinned;
                        self.edit_links(|links| links.edit(&row.id, &draft, epoch()))?;
                    }
                    Item::Snippet(row) => self
                        .edit_snippets(|snippets| {
                            let mut draft = row.draft.clone();
                            draft.pinned = !draft.pinned;
                            snippets.edit(&row, &draft)
                        })
                        .map(|_| ())?,
                }
                self.reload_snippets();
                self.publish(cx);
            }
            ItemAction::Toggle => {
                if let Item::Link(row) = item {
                    self.edit_links(|links| {
                        links.set_enabled(
                            &row.id,
                            if row.enabled {
                                islandcast_core::text_items::Enabled::Off
                            } else {
                                islandcast_core::text_items::Enabled::On
                            },
                        )
                    })?;
                    self.publish(cx);
                }
            }
            ItemAction::HideFromRoot => {
                if let Item::Link(row) = item {
                    let mut draft = row.draft;
                    draft.show_in_root = false;
                    self.edit_links(|links| links.edit(&row.id, &draft, epoch()))?;
                    self.publish(cx);
                }
            }
            ItemAction::Duplicate => {
                if let Item::Link(row) = item {
                    self.edit_links(|links| links.duplicate(&row.id, epoch()))?;
                    self.publish(cx);
                }
            }
            ItemAction::Reveal => {
                match item {
                    Item::Link(row) => {
                        let links = self.links.borrow();
                        links
                            .as_ref()
                            .map_err(Clone::clone)?
                            .reveal(&row.id, &self.home, &MacLinks)
                            .map_err(|error| error.to_string())?;
                    }
                    Item::Snippet(row) => cx.reveal_path(row.id.path()),
                }
                self.hide(cx);
            }
            ItemAction::Create => self.handle(Request::Create(item.kind()), cx),
            ItemAction::Settings => self.handle(Request::Settings(item.kind()), cx),
            ItemAction::Shortcut => self.record(HotKey::item(item), cx),
        }
        Ok(())
    }

    fn edit_palette(
        &self,
        cx: &mut App,
        edit: impl FnOnce(&mut islandcast_core::launcher::palette::Palette),
    ) {
        if let Some(island) = self.island() {
            island.view.update(cx, |view, cx| {
                edit(view.palette_mut());
                crate::save(view.palette(), island.shortcut.get());
                cx.notify();
            });
            self.publish(cx);
        }
    }

    fn remember_browser(&self) {
        if let Some(kind) = self.browser.get() {
            self.return_to.set(ReturnTo::Browse(kind));
        }
    }

    fn delete(&self, item: Item, cx: &mut App) -> Result<(), String> {
        let key = item.key();
        match item {
            Item::Link(row) => {
                self.edit_links(|links| links.delete(&row.id))?;
                // The launcher's own records of a deleted Quicklink go with it
                // (Tinycast/Features/Quicklinks/UI/QuicklinkCoordinator.swift:432-443).
                self.edit_palette(cx, |palette| {
                    palette.favorites.remove(&HashSet::from([key.clone()]));
                    palette.aliases.set_alias("", &key);
                    palette.ranking.reset(&key);
                });
            }
            Item::Snippet(row) => self.edit_snippets(|snippets| snippets.delete(&row))?,
        }
        self.reload_snippets();
        Ok(())
    }

    pub(super) fn ask(
        self: &Rc<Self>,
        confirmation: Confirmation,
        title: &str,
        detail: &str,
        verb: &'static str,
        cx: &mut App,
    ) {
        self.confirmation.replace(Some(confirmation));
        self.present(Screen::Confirm(title.into(), detail.into(), verb), cx);
    }

    fn confirm(self: &Rc<Self>, cx: &mut App) -> Result<(), String> {
        match self.confirmation.take() {
            Some(Confirmation::Delete(item)) => {
                self.delete(item, cx)?;
                self.publish(cx);
                self.leave(cx);
            }
            Some(Confirmation::EnableSnippets) => {
                // Reopened, since nothing watched the folder while Snippets was off.
                self.snippet_preferences(|settings| settings.enabled = true, true, cx)?;
                islandcast_mac::text_items::request_accessibility();
                self.sync_listener(cx);
                self.publish(cx);
                self.leave(cx);
            }
            Some(Confirmation::DefaultHandler(request)) => self.open_link(request, cx),
            None => self.leave(cx),
        }
        Ok(())
    }

    pub(super) fn edit_links<T>(
        &self,
        edit: impl FnOnce(&mut quicklinks::Quicklinks) -> Result<T, quicklinks::Error>,
    ) -> Result<T, String> {
        edit(
            self.links
                .borrow_mut()
                .as_mut()
                .map_err(|error| error.clone())?,
        )
        .map_err(|error| error.to_string())
    }

    fn edit_snippets<T>(
        &self,
        edit: impl FnOnce(&snippets::Snippets) -> Result<T, snippets::Error>,
    ) -> Result<T, String> {
        let library = self.snippets.borrow();
        edit(
            library
                .as_ref()
                .ok_or("The snippet library is unavailable.")?,
        )
        .map_err(|error| error.to_string())
    }

    fn link_preferences(
        &self,
        edit: impl FnOnce(&mut quicklinks::Preferences),
        cx: &mut App,
    ) -> Result<(), String> {
        self.edit_links(|links| {
            let mut preferences = links.preferences()?;
            edit(&mut preferences);
            links.set_preferences(preferences)
        })?;
        self.publish(cx);
        Ok(())
    }

    fn snippet_preferences(
        self: &Rc<Self>,
        edit: impl FnOnce(&mut snippets::Preferences),
        reload: bool,
        cx: &mut App,
    ) -> Result<(), String> {
        {
            let mut stored = self.snippet_preferences.borrow_mut();
            let preferences = stored.as_mut().map_err(|error| error.clone())?;
            let mut next = preferences.clone();
            edit(&mut next);
            next.save(&self.data).map_err(|error| error.to_string())?;
            *preferences = next;
        }
        if reload {
            self.open_snippets();
        }
        self.keywords
            .borrow_mut()
            .update(&self.snapshot.borrow(), self.snippets_enabled());
        self.sync_listener(cx);
        self.publish(cx);
        Ok(())
    }

    fn choose(self: &Rc<Self>, folder: bool, cx: &mut App) {
        let result = cx.prompt_for_paths(PathPromptOptions {
            files: !folder,
            directories: folder,
            multiple: false,
            prompt: Some(
                if folder {
                    "Choose Snippets Folder"
                } else {
                    "Import Quicklinks"
                }
                .into(),
            ),
        });
        let runtime = self.clone();
        cx.spawn(async move |cx| {
            let path = result
                .await
                .ok()
                .and_then(Result::ok)
                .flatten()
                .and_then(|mut paths| paths.pop());
            let Some(path) = path else { return };
            if folder {
                cx.update(|cx| {
                    let result = runtime.snippet_preferences(
                        |settings| settings.folder = Some(path),
                        true,
                        cx,
                    );
                    if let Err(error) = result {
                        runtime.error(error, cx);
                    }
                });
            } else {
                let contents = cx
                    .background_spawn(async move { std::fs::read(path) })
                    .await;
                cx.update(|cx| {
                    match contents
                        .map_err(|error| error.to_string())
                        .and_then(|json| {
                            runtime.edit_links(|links| links.import_json(&json, epoch()))
                        }) {
                        Ok(report) => {
                            runtime.publish(cx);
                            let mut message = format!(
                                "Imported {}. Skipped {} duplicate and {} invalid rows.",
                                report.imported,
                                report.duplicates,
                                report.invalid.len()
                            );
                            for error in report.invalid.iter().take(5) {
                                message.push_str(&format!(
                                    "\nRow {}: {}",
                                    error.index + 1,
                                    error.reason
                                ));
                            }
                            runtime.notice("Import Quicklinks", message, cx);
                        }
                        Err(error) => runtime.error(error, cx),
                    }
                });
            }
        })
        .detach();
    }

    fn export(self: &Rc<Self>, cx: &mut App) {
        let exported = self.edit_links(|links| Ok((links.export_json()?, links.list()?.len())));
        let (bytes, count) = match exported {
            Ok(exported) => exported,
            Err(error) => return self.error(error, cx),
        };
        let result = cx.prompt_for_new_path(&self.home, Some("Quicklinks.json"));
        let runtime = self.clone();
        cx.spawn(async move |cx| {
            if let Ok(Ok(Some(path))) = result.await {
                let written = cx
                    .background_spawn(async move { write_export(&path, &bytes) })
                    .await;
                // Tinycast/Features/Quicklinks/UI/QuicklinkCoordinator.swift:461 confirms it in the HUD.
                match written {
                    Ok(()) => {
                        if let Some(island) = runtime.island() {
                            island.display_sound.show_message(
                                islandcast_core::launcher::system_action::Feedback {
                                    title: format!("Exported {count} Quicklinks").into(),
                                    is_no_op: false,
                                },
                                cx,
                            );
                        }
                    }
                    Err(error) => cx.update(|cx| runtime.error(error, cx)),
                }
            }
        })
        .detach();
    }

    pub(super) fn current_target(&self) -> Option<TextTarget> {
        self.target
            .borrow()
            .clone()
            .or_else(|| TextTarget::frontmost().ok())
    }

    pub(super) fn internal(self: &Rc<Self>, route: &str, cx: &mut App) {
        let route = route.strip_prefix("islandcast://").unwrap_or(route);
        // The route and its inputs are separate parts of the link
        // (Tinycast/Features/DeepLinks/Model/DeepLink.swift:21); inputs are not used yet.
        let route = route
            .split(['?', '#'])
            .next()
            .unwrap_or_default()
            .trim_matches('/');
        let Some(island) = self.island() else { return };
        if route == "settings" {
            crate::later_settings(&island, None, cx);
        } else if let Some(tab) = route
            .strip_prefix("settings/")
            .and_then(islandcast_core::settings::tab::Tab::from_slug)
        {
            crate::later_settings(&island, Some(tab), cx);
        } else if route == "about" {
            crate::later_settings(
                &island,
                Some(islandcast_core::settings::tab::Tab::About),
                cx,
            );
        } else if let Some((command, request)) = route
            .strip_prefix("command/")
            .and_then(|id| {
                islandcast_core::launcher::command::Command::for_entry_id(&format!("command:{id}"))
            })
            .and_then(|command| Some((command, super::command_request(command)?)))
        {
            // The gate a shortcut has, reported, since a link has no other way to say no
            // (Tinycast/Features/DeepLinks/UI/DeepLinkCoordinator.swift:131-138).
            let enabled = match request {
                Request::Browse(LibraryKind::Snippets)
                | Request::Create(LibraryKind::Snippets)
                | Request::CreateSnippetFromSelection => self.snippets_enabled() == Enabled::On,
                _ => self.library.read(cx).quicklinks.enabled,
            };
            if enabled {
                self.handle(request, cx);
            } else {
                self.error(format!("“{}” is turned off", command.name()), cx);
            }
        } else if route == "launcher" {
            self.leave(cx);
        } else {
            self.error("This Islandcast route is unavailable.", cx);
        }
    }
}

fn write_export(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let folder = path
        .parent()
        .ok_or_else(|| io::Error::other("Missing export directory"))?;
    let mut file = tempfile::NamedTempFile::new_in(folder)?;
    file.write_all(bytes)?;
    file.as_file().sync_all()?;
    file.persist(path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::write_export;
    use std::fs;
    use std::os::unix::fs::symlink;

    #[test]
    fn export_replaces_the_destination_without_writing_through_a_link() {
        let directory = tempfile::tempdir().unwrap();
        let original = directory.path().join("original.json");
        fs::write(&original, b"existing export").unwrap();
        let destination = directory.path().join("Quicklinks.json");
        symlink(&original, &destination).unwrap();

        write_export(&destination, b"new export").unwrap();

        assert_eq!(fs::read(&original).unwrap(), b"existing export");
        assert_eq!(fs::read(&destination).unwrap(), b"new export");
        assert!(!fs::symlink_metadata(destination).unwrap().is_symlink());
    }
}
