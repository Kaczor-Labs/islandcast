//! `islandcast-ctl <command>` or `islandcast-ctl push …`: one line to the running island's
//! socket, for Hyprland keybindings. Exits 0 when the island took it, 1 when it could not be
//! reached or refused, and 2 for bad arguments.

use std::process::ExitCode;

use islandcast_core::ipc::parse_push;
use islandcast_linux::ipc::{self, Command, Request};

const USAGE: &str = "usage: islandcast-ctl <toggle-launcher|toggle-overview|open-settings|status>\n       islandcast-ctl push --kind …";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let request = match args.split_first() {
        Some((first, rest)) if first == "push" => match parse_push(rest) {
            Ok(event) => Request::Push(event),
            Err(error) => {
                eprintln!("{error}");
                return ExitCode::from(2);
            }
        },
        Some((first, [])) => match Command::parse(first) {
            Some(command) => Request::Command(command),
            None => return usage(),
        },
        _ => return usage(),
    };
    let Some(path) = ipc::socket_path(std::env::var_os("XDG_RUNTIME_DIR").as_deref()) else {
        eprintln!("islandcast-ctl: XDG_RUNTIME_DIR is not an absolute path");
        return ExitCode::FAILURE;
    };
    match ipc::send(&path, &request) {
        Ok(text) => {
            if let Some(text) = text {
                println!("{text}");
            }
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("islandcast-ctl: {error}");
            ExitCode::FAILURE
        }
    }
}

fn usage() -> ExitCode {
    eprintln!("{USAGE}");
    ExitCode::from(2)
}
