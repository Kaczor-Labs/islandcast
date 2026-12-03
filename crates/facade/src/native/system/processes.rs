use std::collections::BTreeMap;

use core_rules::processes::{Identity, Signal, Target, list};
use islandcast_mac::processes as mac;
use serde::Deserialize;
use serde_json::{Value, json};

use super::error;

#[derive(Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub(in crate::native) enum Input {
    Snapshot,
    Signal {
        pid: i32,
        generation: u64,
        force: bool,
    },
    Close,
}

#[derive(Default)]
pub(super) struct Host {
    rows: BTreeMap<i32, Identity>,
    generation: u64,
}

impl Host {
    pub(super) fn update(&mut self, input: Input) -> Value {
        match input {
            Input::Snapshot => {
                let (apps, others) = mac::snapshot();
                let rows = list(apps, others, std::process::id());
                self.generation = self.generation.wrapping_add(1);
                self.rows = rows
                    .iter()
                    .filter_map(|row| Some((row.pid, row.identity?)))
                    .collect();
                let rows: Vec<_> = rows.into_iter().map(|row| {
                    json!({"pid":row.pid,"name":row.name,"path":row.path,"bundle_id":row.bundle_id,
                        "is_app":row.is_app,"memory":row.memory,"can_signal":row.identity.is_some()})
                }).collect();
                json!({"generation":self.generation,"rows":rows})
            }
            Input::Signal {
                pid,
                generation,
                force,
            } => {
                let target = match Target::new(pid, std::process::id()) {
                    Ok(target) => target,
                    Err(problem) => return error(problem),
                };
                let expected = (self.generation == generation)
                    .then(|| self.rows.get(&pid).copied())
                    .flatten();
                let signal = if force {
                    Signal::Kill
                } else {
                    Signal::Terminate
                };
                mac::send(target, signal, expected).map_or_else(error, |()| {
                    self.rows.remove(&pid);
                    json!(true)
                })
            }
            Input::Close => {
                self.rows.clear();
                json!(true)
            }
        }
    }
}
