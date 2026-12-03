// Adapted from Islandcast, crates/mac/src/script_commands/run.rs,
// commit 4ed3fbc943e81ef1e59e1c3ba0d420c0bfb54d13. AGPL-3.0-or-later.

use std::io::{self, ErrorKind};
use std::os::unix::{net::UnixStream, process::ExitStatusExt};
use std::process::Command;

use crate::child_group::{Completion, Output, Run};

use super::{Exit, Finished, GRACE, OutputCapture, Plan, TIMEOUT};

/// Executes a validated script plan once. Closing the peer socket cancels the group.
///
/// # Errors
///
/// Returns an interrupted error on cancellation. The script's exit is recorded in the result.
pub fn run(plan: &Plan, cancel: &UnixStream) -> io::Result<Finished> {
    let mut command = Command::new(&plan.program);
    command
        .args(&plan.arguments)
        .current_dir(&plan.directory)
        .env("ISLANDCAST", "1");
    let mut stdout = OutputCapture::default();
    let mut stderr = OutputCapture::default();
    let run = Run {
        timeout: TIMEOUT,
        cancel: Some(cancel),
        completion: Completion::Script { grace: GRACE },
    };
    let result = run.execute(command, None, |output| {
        match output {
            Output::Stdout(bytes) => stdout.push(bytes),
            Output::Stderr(bytes) => stderr.push(bytes),
            Output::StdoutClosed => {}
        }
        false
    });
    let exit = match result {
        Ok(status) => status
            .code()
            .map(Exit::Code)
            .or_else(|| status.signal().map(Exit::Signal))
            .unwrap_or(Exit::Code(1)),
        Err(error) if error.kind() == ErrorKind::Interrupted => return Err(error),
        Err(error) if error.kind() == ErrorKind::TimedOut => Exit::TimedOut,
        Err(error) => Exit::Start(error.to_string()),
    };
    Ok(Finished::from_captures(exit, stdout, stderr))
}
