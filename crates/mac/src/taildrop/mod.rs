// Ported from Tinycast fa0347111a49e004c6fe2ea2f0491eb41c5d1b1b (AGPL-3.0-or-later).
// Taildrop/Service/TaildropSystem+Live.swift, Taildrop/Model/TaildropSend.swift
// and the shared Apple Events and code signature services.

//! The local CLI, Finder and disk adapters used by Taildrop's worker.

use std::ffi::OsString;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

use core_foundation::url::CFURL;
use islandcast_core::taildrop::{self, CLI_PATHS, Device, Failure, Output, System};
use security_framework::os::macos::code_signing::{Flags, SecRequirement, SecStaticCode};

mod process;

pub use process::Cancellation;

const REQUIREMENT: &str = r#"anchor apple generic and (identifier "io.tailscale.ipn.macsys" or identifier "io.tailscale.ipn.macos") and (certificate leaf[field.1.2.840.113635.100.6.1.9] or certificate 1[field.1.2.840.113635.100.6.2.6] and certificate leaf[field.1.2.840.113635.100.6.1.13] and certificate leaf[subject.OU] = "W5364U7YZB")"#;

#[derive(Debug)]
pub struct Live<'a>(pub &'a Cancellation);

impl System for Live<'_> {
    fn cli(&self) -> Option<&str> {
        CLI_PATHS.into_iter().find(|path| {
            let Ok(path) = std::ffi::CString::new(Path::new(path).as_os_str().as_bytes()) else {
                return false;
            };
            // SAFETY: the CString is a valid, NUL-terminated path for access().
            unsafe { libc::access(path.as_ptr(), libc::X_OK) == 0 }
        })
    }

    fn trusted(&self, cli: &str) -> bool {
        if cli != CLI_PATHS[0] {
            return true;
        }
        let Some(url) = CFURL::from_path(cli, false) else {
            return false;
        };
        let (Ok(code), Ok(requirement)) = (
            SecStaticCode::from_path(&url, Flags::NONE),
            REQUIREMENT.parse::<SecRequirement>(),
        ) else {
            return false;
        };
        code.check_validity(
            Flags::STRICT_VALIDATE | Flags::CHECK_ALL_ARCHITECTURES | Flags::SINGLE_THREADED,
            &requirement,
        )
        .is_ok()
    }

    fn run(&self, tool: &str, args: &[OsString]) -> Result<Output, Failure> {
        process::run(tool, args, self.0)
    }

    fn finder_selection(&self) -> Result<Vec<String>, Failure> {
        crate::taildrop_finder_selection(|| self.check_cancelled())
    }

    fn is_folder(&self, path: &Path) -> Option<bool> {
        std::fs::metadata(path)
            .ok()
            .map(|metadata| metadata.is_dir())
    }

    fn scratch(&self) -> Result<tempfile::TempDir, Failure> {
        tempfile::Builder::new()
            .prefix("Taildrop-")
            .tempdir()
            .map_err(|_| Failure::Tool)
    }

    fn check_cancelled(&self) -> Result<(), Failure> {
        self.0.check()
    }
}

/// Sends a job using the Finder selection supplied by the app after target validation.
pub fn send_in_worker(
    cancel: &Cancellation,
    target: &Device,
    cli: Option<&str>,
    selection: impl Fn() -> Result<Vec<String>, Failure>,
    progress: impl FnMut(usize, usize),
) -> Result<usize, Failure> {
    taildrop::send(
        target,
        &Worker {
            live: Live(cancel),
            cli,
            selection,
        },
        progress,
    )
}

struct Worker<'a, Selection> {
    live: Live<'a>,
    cli: Option<&'a str>,
    selection: Selection,
}

impl<Selection: Fn() -> Result<Vec<String>, Failure>> System for Worker<'_, Selection> {
    fn cli(&self) -> Option<&str> {
        self.cli.or_else(|| self.live.cli())
    }

    fn trusted(&self, cli: &str) -> bool {
        self.live.trusted(cli)
    }

    fn run(&self, tool: &str, args: &[OsString]) -> Result<Output, Failure> {
        self.live.run(tool, args)
    }

    fn finder_selection(&self) -> Result<Vec<String>, Failure> {
        (self.selection)()
    }

    fn is_folder(&self, path: &Path) -> Option<bool> {
        self.live.is_folder(path)
    }

    fn scratch(&self) -> Result<tempfile::TempDir, Failure> {
        self.live.scratch()
    }

    fn check_cancelled(&self) -> Result<(), Failure> {
        self.live.check_cancelled()
    }
}
