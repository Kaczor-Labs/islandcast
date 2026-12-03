mod clipboard;
mod launcher;
mod push;
#[cfg(target_os = "macos")]
mod system;

use std::path::Path;

use core_rules::{Rect, chord::Chord, island, launcher::stored::Stored, settings::search};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{
    INTERNAL, INVALID_ARGUMENT, INVALID_ENVELOPE, IcBuf, IcCore, Status, UNSUPPORTED_VERSION,
    frame, protocol, shell::IcDisplay, with_core,
};

pub(super) const SCHEMA_VERSION: u32 = 2;

#[derive(Deserialize)]
struct Schema {
    version: u32,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum Request {
    Placement {
        displays: Vec<IcDisplay>,
        appearance: island::Appearance,
        active: u16,
    },
    Clipboard(clipboard::Input),
    ClipboardPreference,
    Push(push::Input),
    #[cfg(target_os = "macos")]
    System(system::Input),
    Launcher(launcher::Input),
    SettingsSearch {
        query: String,
    },
    Shortcut {
        settings: Value,
        proposed: Option<Chord>,
    },
}

#[derive(Default)]
pub(super) struct Native {
    clipboard: clipboard::Monitor,
    launcher: launcher::Launcher,
    push: push::Push,
    #[cfg(target_os = "macos")]
    system: system::Host,
}

impl Native {
    pub(super) fn needs_main_thread(&self) -> bool {
        #[cfg(target_os = "macos")]
        {
            self.system.started() && !islandcast_mac::is_main_thread()
        }
        #[cfg(not(target_os = "macos"))]
        false
    }

    fn update(&mut self, request: Request, data: Option<&Path>) -> Result<Value, Status> {
        Ok(match request {
            Request::Placement {
                displays,
                appearance,
                active,
            } => {
                let displays = displays
                    .into_iter()
                    .map(TryInto::try_into)
                    .collect::<Result<Vec<_>, _>>()?;
                let bounds = island::pill_frame_with(&displays, appearance).map(
                    |Rect {
                         x,
                         y,
                         width,
                         height,
                     }| {
                        json!({ "x": x, "y": y, "width": width, "height": height })
                    },
                );
                json!({ "bounds": bounds, "alpha": appearance.opacity.tint_alpha(),
                    "role": island::activity::Role::first_present(active).map(|role| role as u8) })
            }
            Request::Clipboard(input) => self.clipboard.update(input),
            Request::ClipboardPreference => json!(
                data.and_then(|data| core_rules::clipboard::History::saved_settings(
                    &core_rules::clipboard::folder(data)
                ))
                .is_some_and(|settings| settings.history_enabled)
            ),
            Request::Push(input) => self.push.update(input),
            #[cfg(target_os = "macos")]
            Request::System(input) => {
                let updates_window_commands = input.updates_window_commands();
                let result = self.system.update(input, data)?;
                if updates_window_commands {
                    self.launcher
                        .set_window_commands(self.system.window_entries());
                }
                result
            }
            Request::Launcher(input) => self.launcher.update(input),
            Request::SettingsSearch { query } => {
                let rows: Vec<_> = search::results(&query, usize::MAX).into_iter().map(|row| {
                    json!({ "id": row.id(), "page": row.tab().title(), "title": row.title(),
                        "breadcrumb": row.breadcrumb(), "target": row.target().map(|_| row.title()) })
                }).collect();
                json!(rows)
            }
            Request::Shortcut { settings, proposed } => {
                let stored = Stored::from_json(&settings.to_string());
                let chord = stored.shortcut();
                json!({ "chord": chord, "keycaps": chord.map(|chord| chord.keycaps()),
                    "collision": proposed.is_some_and(|chord| {
                        #[cfg(target_os = "macos")]
                        if self.system.window_owns_chord(chord) {
                            return true;
                        }
                        stored.application_hotkeys.values().any(|other| *other == chord)
                            || stored.file_search_shortcut == Some(chord)
                    }) })
            }
        })
    }
}

/// # Safety
/// The handle and input obey `with_core` and `frame`. The output is writable and
/// disjoint from both and holds no live buffer.
#[unsafe(no_mangle)]
unsafe extern "C" fn ic_native_update(
    core: *mut IcCore,
    data: *const u8,
    len: u32,
    out: *mut IcBuf,
) -> Status {
    if out.is_null() {
        return INVALID_ARGUMENT;
    }
    // SAFETY: The caller guarantees writable, disjoint output storage.
    unsafe { out.write(IcBuf::default()) };
    // SAFETY: The caller guarantees exclusive handle access and a readable input.
    unsafe {
        with_core(core, |core| {
            if core.native.needs_main_thread() {
                return Err(INVALID_ARGUMENT);
            }
            let input = protocol::object_text(frame(data, len)?)?;
            let schema: Schema = serde_json::from_str(input).map_err(|_| INVALID_ENVELOPE)?;
            if schema.version != SCHEMA_VERSION {
                return Err(UNSUPPORTED_VERSION);
            }
            let request = serde_json::from_str(input).map_err(|_| INVALID_ENVELOPE)?;
            let response = core.native.update(request, core.data.as_deref())?;
            let bytes = serde_json::to_vec(&response).map_err(|_| INTERNAL)?;
            let len = u32::try_from(bytes.len()).map_err(|_| INTERNAL)?;
            out.write(IcBuf {
                data: Box::into_raw(bytes.into_boxed_slice()).cast(),
                len,
            });
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests;
