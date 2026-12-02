mod bluetooth;
mod display_sound;
mod input;
mod mac_tools;
mod processes;
mod script_commands;
mod window_management;

use std::{cell::Cell, path::Path};

use islandcast_mac::is_main_thread;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{INVALID_ARGUMENT, Status};

#[derive(Deserialize)]
#[serde(tag = "feature", rename_all = "snake_case")]
pub(super) enum Input {
    Lifecycle(Lifecycle),
    Bluetooth(bluetooth::Input),
    DisplaySound(display_sound::Input),
    HyperKey(input::HyperInput),
    KeyboardMouse(input::KeyboardInput),
    MacTools(mac_tools::Input),
    Processes(processes::Input),
    ScriptCommands(script_commands::Input),
    WindowManagement(window_management::Input),
}

#[derive(Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub(super) enum Lifecycle {
    Start,
    Stop,
    RefreshPermissions,
}

impl Input {
    pub(super) fn updates_window_commands(&self) -> bool {
        matches!(
            self,
            Self::Lifecycle(Lifecycle::Start | Lifecycle::Stop)
                | Self::WindowManagement(
                    window_management::Input::Configure { .. }
                        | window_management::Input::Bind { .. }
                        | window_management::Input::AddSize { .. }
                )
        )
    }
}

thread_local! {
    static RUNNING: Cell<bool> = const { Cell::new(false) };
}

#[derive(Default)]
pub(super) struct Host {
    bluetooth: bluetooth::Host,
    display: display_sound::Host,
    input: input::Host,
    tools: mac_tools::Host,
    processes: processes::Host,
    scripts: script_commands::Host,
    windows: Option<window_management::Host>,
    started: bool,
}

impl Host {
    fn stop(&mut self) {
        if self.started {
            self.windows = None;
            self.input.stop();
            self.display.stop();
            self.bluetooth.stop();
            self.started = false;
            RUNNING.set(false);
        }
    }

    pub(super) fn window_owns_chord(&self, chord: core_rules::chord::Chord) -> bool {
        self.windows
            .as_ref()
            .is_some_and(|host| host.owns_chord(chord))
    }

    pub(super) fn window_entries(&self) -> Vec<core_rules::launcher::index::Entry> {
        self.windows
            .as_ref()
            .and_then(|host| host.entries().ok())
            .unwrap_or_default()
    }

    pub(super) fn started(&self) -> bool {
        self.started
    }

    pub(super) fn update(&mut self, input: Input, data: Option<&Path>) -> Result<Value, Status> {
        if matches!(
            &input,
            Input::Lifecycle(_)
                | Input::Bluetooth(_)
                | Input::DisplaySound(_)
                | Input::HyperKey(_)
                | Input::KeyboardMouse(_)
                | Input::WindowManagement(_)
        ) && !is_main_thread()
        {
            return Err(INVALID_ARGUMENT);
        }
        Ok(match input {
            Input::Lifecycle(Lifecycle::Start) => {
                let Some(data) = data else {
                    return Err(INVALID_ARGUMENT);
                };
                if !self.started {
                    if RUNNING.replace(true) {
                        return Ok(error("System adapters already have an owner."));
                    }
                    self.started = true;
                    self.bluetooth.start(data);
                    self.display.start(data);
                    self.input.start(data);
                    self.windows = window_management::Host::open(data).ok();
                }
                json!(true)
            }
            Input::Lifecycle(Lifecycle::Stop) => {
                self.stop();
                json!(true)
            }
            Input::Lifecycle(Lifecycle::RefreshPermissions) => {
                self.display.refresh_permissions();
                self.input.refresh_permissions();
                json!(true)
            }
            Input::Bluetooth(input) => self.bluetooth.update(input, data),
            Input::DisplaySound(input) => self.display.update(input),
            Input::HyperKey(input) => self.input.hyper(input, data),
            Input::KeyboardMouse(input) => self.input.keyboard(input),
            Input::MacTools(input) => self.tools.update(input, data),
            Input::Processes(input) => self.processes.update(input),
            Input::ScriptCommands(input) => self.scripts.update(input, data),
            Input::WindowManagement(input) => self.windows.as_mut().map_or_else(
                || json!({"error":"Window Management is unavailable."}),
                |host| host.update(input),
            ),
        })
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        self.stop();
    }
}

fn error(message: impl std::fmt::Display) -> Value {
    json!({ "error": message.to_string() })
}

fn save(data: &Path, file: &str, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    std::fs::create_dir_all(data)?;
    let mut temporary = tempfile::NamedTempFile::new_in(data)?;
    temporary.write_all(bytes)?;
    temporary.as_file().sync_all()?;
    temporary.persist(data.join(file))?;
    Ok(())
}
