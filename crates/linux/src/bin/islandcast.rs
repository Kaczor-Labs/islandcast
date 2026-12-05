//! `islandcast push …`, `islandcast toggle <view>`, `islandcast open <view>`, `islandcast close`
//! and `islandcast status`: one line to the running island's socket, for scripts and Hyprland
//! keybindings. Exits 0 when the island took it, 1 when it could not be reached or refused,
//! and 2 for bad arguments.

use std::process::ExitCode;

use islandcast_core::ipc::parse_push;
use islandcast_linux::ipc::{self, Control, Request, View};

const USAGE: &str = "usage: islandcast push --kind …
       islandcast toggle <view>
       islandcast open <view>
       islandcast close
       islandcast status
views: launcher overview waiting ai-usage now-playing day timer alarm system clipboard emoji settings";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    let view = |name: &str| name.parse::<View>().ok();
    let request = match words.as_slice() {
        ["--help" | "-h"] => {
            println!("{USAGE}");
            return ExitCode::SUCCESS;
        }
        ["--version" | "-V"] => {
            println!("islandcast {}", env!("CARGO_PKG_VERSION"));
            return ExitCode::SUCCESS;
        }
        ["push", ..] => match parse_push(&args[1..]) {
            Ok(event) => Request::Push(event),
            Err(error) => {
                eprintln!("{error}");
                return ExitCode::from(2);
            }
        },
        ["toggle", name] => match view(name) {
            Some(view) => Request::Control(Control::Toggle { view }),
            None => return usage(),
        },
        ["open", name] => match view(name) {
            Some(view) => Request::Control(Control::Open { view }),
            None => return usage(),
        },
        ["close"] => Request::Control(Control::Close {}),
        ["status"] => Request::Control(Control::Status {}),
        _ => return usage(),
    };
    let Some(path) = ipc::socket_path_from_env() else {
        eprintln!(
            "islandcast: neither XDG_RUNTIME_DIR, XDG_STATE_HOME nor HOME is an absolute path"
        );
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
            eprintln!("islandcast: {error}");
            ExitCode::FAILURE
        }
    }
}

fn usage() -> ExitCode {
    eprintln!("{USAGE}");
    ExitCode::from(2)
}
