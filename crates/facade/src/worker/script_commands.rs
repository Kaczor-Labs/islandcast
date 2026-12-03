use std::fs::File;
use std::io::{self, ErrorKind, Write};
use std::os::fd::AsFd;
use std::path::PathBuf;

use core_rules::script_commands::{self, Exit, Plan, read_executable_header};
use rustix::fs::{Mode, OFlags, open, openat};
use serde::{Deserialize, Serialize};

use super::{jobs, serve::Control};

#[derive(Deserialize)]
struct Request {
    program: PathBuf,
    arguments: Vec<String>,
    directory: PathBuf,
    stage: PathBuf,
}

#[derive(Serialize)]
struct ResultMetadata {
    exit: Exit,
    truncated: bool,
}

pub(super) fn run(bytes: &[u8], control: &Control) -> io::Result<Vec<u8>> {
    let Request {
        program,
        arguments,
        directory,
        stage,
    } = jobs::json(bytes)?;
    jobs::absolute(&program)?;
    jobs::absolute(&directory)?;
    jobs::absolute(&stage)?;
    if program.parent() != Some(directory.as_path()) {
        return Err(io::Error::new(
            ErrorKind::InvalidInput,
            "expected the script's directory",
        ));
    }
    let header = read_executable_header(&program)
        .map_err(|error| io::Error::new(ErrorKind::InvalidInput, error))?;
    if arguments.len() != header.arguments.len()
        || arguments.iter().any(|argument| argument.contains('\0'))
    {
        return Err(io::Error::new(
            ErrorKind::InvalidInput,
            "invalid script argument list",
        ));
    }
    let stage = open(
        stage,
        OFlags::RDONLY | OFlags::CLOEXEC | OFlags::DIRECTORY | OFlags::NOFOLLOW,
        Mode::empty(),
    )?;
    let cancel = control.cancellation_socket()?;
    let plan = Plan {
        program,
        arguments,
        directory,
    };
    let finished = script_commands::run(&plan, &cancel)?;
    if control.cancelled() {
        return Err(io::Error::new(ErrorKind::Interrupted, "script cancelled"));
    }
    write_stream(&stage, "stdout", &finished.stdout)?;
    write_stream(&stage, "stderr", &finished.stderr)?;
    serde_json::to_vec(&ResultMetadata {
        exit: finished.exit,
        truncated: finished.truncated,
    })
    .map_err(io::Error::other)
}

fn write_stream(stage: impl AsFd, name: &str, bytes: &[u8]) -> io::Result<()> {
    let fd = openat(
        stage,
        name,
        OFlags::WRONLY | OFlags::CLOEXEC | OFlags::CREATE | OFlags::EXCL,
        Mode::RUSR | Mode::WUSR,
    )?;
    File::from(fd).write_all(bytes)
}
