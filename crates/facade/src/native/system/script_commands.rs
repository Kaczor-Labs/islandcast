use std::path::{Path, PathBuf};

use core_rules::{script_commands::Mode, text_items::placeholders::Arguments};
use islandcast_mac::script_commands as mac;
use serde::Deserialize;
use serde_json::{Value, json};

use super::error;

#[derive(Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub(in crate::native) enum Input {
    Scan { directory: Option<PathBuf> },
    Prepare { id: String, arguments: Arguments },
    SetDirectory { directory: PathBuf },
}

#[derive(Default)]
pub(super) struct Host(mac::Host);

impl Host {
    pub(super) fn update(&mut self, input: Input, data: Option<&Path>) -> Value {
        match input {
            Input::Scan { directory } => {
                let Some(directory) = directory.or_else(|| data.and_then(mac::directory)) else {
                    return error("The script directory is unavailable.");
                };
                if !directory.is_absolute() {
                    return error("The script directory must be absolute.");
                }
                let catalogue = self.0.reload(&directory);
                let commands: Vec<_> = catalogue
                    .commands
                    .iter()
                    .map(|script| {
                        let entry = script.entry();
                        json!({"id":entry.id,"title":entry.name,"subtitle":entry.subtitle,
                            "symbol":script.header.symbol(),"mode":mode(script.header.mode),
                            "arguments":entry.arguments.iter().map(|field| json!({
                                "name":field.name,"required":field.required,"default":field.default,
                                "options":field.options
                            })).collect::<Vec<_>>()
                        })
                    })
                    .collect();
                json!({"directory":directory,"commands":commands,"skipped":catalogue.skipped.len()})
            }
            Input::Prepare { id, arguments } => match self.0.prepare(&id, &arguments) {
                Ok(Some(job)) => json!({"program":job.plan.program,"directory":job.plan.directory,
                    "arguments":job.plan.arguments,"mode":mode(job.mode),"title":job.title}),
                Ok(None) => error("This script is no longer listed."),
                Err(problem) => error(problem),
            },
            Input::SetDirectory { directory } => {
                let Some(data) = data else {
                    return error("The data directory is unavailable.");
                };
                if let Err(problem) = mac::save_directory(data, &directory) {
                    return error(problem);
                }
                self.0 = mac::Host::default();
                json!(true)
            }
        }
    }
}

fn mode(mode: Mode) -> &'static str {
    match mode {
        Mode::Silent => "silent",
        Mode::Compact => "compact",
        Mode::FullOutput => "full_output",
        Mode::IslandCard => "island_card",
    }
}
