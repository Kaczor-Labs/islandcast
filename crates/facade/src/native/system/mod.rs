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
    pub(super) fn updates_script_commands(&self) -> bool {
        matches!(
            self,
            Self::ScriptCommands(
                script_commands::Input::Scan { .. } | script_commands::Input::SetDirectory { .. }
            )
        )
    }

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

    pub(super) fn script_entries(&self) -> Vec<core_rules::launcher::index::Entry> {
        self.scripts.entries()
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
        if self.started && matches!(&input, Input::MacTools(_) | Input::Processes(_)) {
            return Err(INVALID_ARGUMENT);
        }
        Ok(match input {
            Input::Lifecycle(Lifecycle::Start) => {
                let Some(data) = data else {
                    return Err(INVALID_ARGUMENT);
                };
                if !self.started {
                    if let Err(problem) = claim_owner() {
                        return Ok(problem);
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

fn claim_owner() -> Result<(), Value> {
    if RUNNING.replace(true) {
        return Err(error("System adapters already have an owner."));
    }
    Ok(())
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lifecycle_start_refuses_a_worker_thread() {
        use crate::{OK, ic_core_close, ic_core_open, native::tests::system_request};
        use std::{os::unix::ffi::OsStrExt, ptr};

        assert!(!is_main_thread());
        let directory = tempfile::tempdir().unwrap();
        let data = directory.path().as_os_str().as_bytes();
        // SAFETY: The handle is exclusively owned by this test thread.
        unsafe {
            let mut core = ptr::null_mut();
            assert_eq!(
                ic_core_open(data.as_ptr(), data.len().try_into().unwrap(), &mut core),
                OK
            );
            // Reserve the owner so even a missing thread guard cannot start observers.
            RUNNING.set(true);
            let result = system_request(core, json!({"feature":"lifecycle","event":"start"}));
            RUNNING.set(false);
            assert_eq!(ic_core_close(core), OK);
            assert_eq!(result, (INVALID_ARGUMENT, Value::Null));
        }
    }

    #[test]
    fn lifecycle_stop_refuses_a_worker_thread() {
        use crate::{OK, ic_core_close, ic_core_open, native::tests::system_request};
        use std::ptr;

        assert!(!is_main_thread());
        // SAFETY: This test owns the handle. Setting the flag creates no observers.
        unsafe {
            let mut core = ptr::null_mut();
            assert_eq!(ic_core_open(ptr::null(), 0, &mut core), OK);
            let stop = json!({"feature":"lifecycle","event":"stop"});
            for started in [false, true] {
                (*core).native.system.started = started;
                let result = system_request(core, stop.clone());
                assert_eq!(result, (INVALID_ARGUMENT, Value::Null), "started={started}");
                assert_eq!((*core).native.system.started, started);
            }
            (*core).native.system.started = false;
            assert_eq!(ic_core_close(core), OK);
        }
    }

    #[test]
    fn native_update_rejects_live_handle_on_a_worker_thread() {
        use crate::{
            IcBuf, OK, ic_buf_free, ic_core_close, ic_core_open,
            native::{SCHEMA_VERSION, ic_native_update},
        };
        use std::ptr;

        assert!(!is_main_thread());
        let request = json!({"version": SCHEMA_VERSION, "kind":"clipboard_preference"}).to_string();
        // SAFETY: This test owns the handle and lends disjoint, live buffers.
        unsafe {
            let mut core = ptr::null_mut();
            assert_eq!(ic_core_open(ptr::null(), 0, &mut core), OK);
            (*core).native.system.started = true;
            let mut out = IcBuf::default();
            let status = ic_native_update(
                core,
                request.as_ptr(),
                request.len().try_into().unwrap(),
                &mut out,
            );
            let empty = out.data.is_null() && out.len == 0;
            assert_eq!(ic_buf_free(out), OK);
            (*core).native.system.started = false;
            assert_eq!(ic_core_close(core), OK);
            assert_eq!(status, INVALID_ARGUMENT);
            assert!(empty);
        }
    }

    #[test]
    fn closing_a_live_handle_refuses_a_worker_thread() {
        use crate::{OK, ic_core_close, ic_core_open};
        use std::ptr;

        assert!(!is_main_thread());
        // SAFETY: The handle is exclusively owned by this test thread. The started
        // flag simulates an active handle without creating any platform observers.
        unsafe {
            let mut core = ptr::null_mut();
            assert_eq!(ic_core_open(ptr::null(), 0, &mut core), OK);
            (*core).native.system.started = true;
            assert_eq!(ic_core_close(core), INVALID_ARGUMENT);
            (*core).native.system.started = false;
            assert_eq!(ic_core_close(core), OK);
        }
    }

    #[test]
    fn a_reserved_owner_is_not_replaced() {
        RUNNING.set(true);
        assert!(claim_owner().is_err());
        assert!(RUNNING.replace(false));
        assert!(claim_owner().is_ok());
        assert!(RUNNING.replace(false));
    }

    #[test]
    fn blocking_requests_refuse_the_live_handle() {
        let mut host = Host::default();
        host.started = true;
        for request in [
            json!({"feature":"mac_tools","event":"undo"}),
            json!({"feature":"processes","event":"close"}),
            json!({"feature":"script_commands","event":"scan"}),
        ] {
            let input = serde_json::from_value(request.clone()).unwrap();
            assert_eq!(host.update(input, None), Err(INVALID_ARGUMENT), "{request}");
        }
    }
}
