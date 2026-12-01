// Ported from Tinycast fa0347111a49e004c6fe2ea2f0491eb41c5d1b1b (AGPL-3.0-or-later).
// Taildrop/Service/TaildropSystem+Live.swift (TaildropProcess).

use std::ffi::OsString;
use std::io::{self, Read};
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::Duration;

use islandcast_core::taildrop::{Failure, Output};

const POLL: Duration = Duration::from_millis(25);

pub(super) fn run(
    program: &str,
    args: &[OsString],
    check_cancelled: impl Fn() -> Result<(), Failure>,
) -> Result<Output, Failure> {
    check_cancelled()?;
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|_| Failure::Tool)?;

    // Concurrently drain both pipes, so a full stderr pipe cannot hold stdout open.
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    thread::scope(|scope| {
        let output = scope.spawn(|| read(stdout));
        let errors = scope.spawn(|| read(stderr));
        let status = loop {
            if let Err(cancelled) = check_cancelled() {
                terminate(&mut child);
                break Err(cancelled);
            }
            match child.try_wait() {
                Ok(Some(status)) => break Ok(status),
                Ok(None) => thread::sleep(POLL),
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                Err(_) => {
                    terminate(&mut child);
                    break Err(Failure::Tool);
                }
            }
        }?;
        check_cancelled()?;
        Ok(Output {
            success: status.success(),
            text: output.join().map_err(|_| Failure::Tool)??,
            errors: errors.join().map_err(|_| Failure::Tool)??,
        })
    })
}

fn read(pipe: Option<impl Read>) -> Result<String, Failure> {
    let mut bytes = Vec::new();
    pipe.ok_or(Failure::Tool)?
        .read_to_end(&mut bytes)
        .map_err(|_| Failure::Tool)?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

fn terminate(child: &mut Child) {
    if let Ok(pid) = i32::try_from(child.id()) {
        // SAFETY: the child has not been reaped, so its PID still identifies the spawned tool.
        unsafe { libc::kill(pid, libc::SIGTERM) };
        for _ in 0..8 {
            if matches!(child.try_wait(), Ok(Some(_))) {
                return;
            }
            thread::sleep(POLL);
        }
    }
    let _ = child.kill();
    let _ = child.wait();
}

#[cfg(test)]
mod tests {
    // Ported from Tests/nc-Taildrop-process-test.swift.
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Instant;

    use super::*;

    #[test]
    fn captures_output_and_errors_without_joining_arguments() {
        let output = run("/bin/echo", &["hi".into(), "a b".into()], || Ok(())).unwrap();
        assert!(output.success);
        assert_eq!(output.text, "hi a b\n");
        assert!(output.errors.is_empty());

        let args = ["-c", "echo error >&2; exit 3"].map(OsString::from);
        let output = run("/bin/sh", &args, || Ok(())).unwrap();
        assert!(!output.success);
        assert_eq!(output.errors, "error\n");
        assert!(output.text.is_empty());
    }

    #[test]
    fn cancelling_reaps_the_running_tool() {
        let scratch = tempfile::tempdir().unwrap();
        let pid_file = scratch.path().join("pid");
        let cancel = AtomicBool::new(false);
        let args = [
            "-c".into(),
            "echo $$ > \"$0\"; exec /usr/bin/yes > /dev/null".into(),
            pid_file.clone().into_os_string(),
        ];
        thread::scope(|scope| {
            let worker = scope.spawn(|| {
                run("/bin/sh", &args, || {
                    if cancel.load(Ordering::Acquire) {
                        Err(Failure::Cancelled)
                    } else {
                        Ok(())
                    }
                })
            });
            let start = Instant::now();
            let pid = loop {
                if let Some(pid) = std::fs::read_to_string(&pid_file)
                    .ok()
                    .and_then(|text| text.trim().parse::<libc::pid_t>().ok())
                {
                    break Some(pid);
                }
                if start.elapsed() >= Duration::from_secs(5) {
                    break None;
                }
                thread::sleep(POLL);
            };
            cancel.store(true, Ordering::Release);
            assert!(matches!(worker.join().unwrap(), Err(Failure::Cancelled)));
            let pid = pid.expect("the test tool started");
            // SAFETY: signal 0 checks the PID without sending a signal.
            assert_eq!(unsafe { libc::kill(pid, 0) }, -1);
            assert_eq!(io::Error::last_os_error().raw_os_error(), Some(libc::ESRCH));
        });
    }
}
