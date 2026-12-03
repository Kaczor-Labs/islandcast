use std::{path::Path, sync::Mutex};

use core_rules::mac_tools::{self, Error, FinderTweaks, Tweak};
use islandcast_mac::mac_tools::{Defaults, SudoLocal};
use serde::Deserialize;
use serde_json::{Value, json};

use super::error;

static FINDER_WRITE: Mutex<()> = Mutex::new(());

#[derive(Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub(in crate::native) enum Input {
    Snapshot,
    Set { id: String, enabled: bool },
    Undo,
    TouchId { enabled: bool },
}

#[derive(Default)]
pub(super) struct Host(Option<FinderTweaks<Defaults>>);

impl Host {
    pub(super) fn update(&mut self, input: Input, data: Option<&Path>) -> Value {
        if let Input::TouchId { enabled } = input {
            return mac_tools::set_touch_id(&SudoLocal, enabled).map_or_else(
                |problem| {
                    if problem == Error::Cancelled {
                        json!(null)
                    } else {
                        error(problem)
                    }
                },
                |status| json!(status == mac_tools::TouchIdStatus::Enabled),
            );
        }
        let Some(data) = data else {
            return error("The recovery journal is unavailable.");
        };
        let finder = self
            .0
            .get_or_insert_with(|| FinderTweaks::new(Defaults, data));
        match input {
            Input::Snapshot => {
                let snapshot = finder.snapshot();
                let tweaks: Vec<_> = snapshot.tweaks.into_iter().map(|tweak| {
                    json!({"id":tweak.tweak.id(),"enabled":tweak.on,"managed":tweak.managed,"changed":tweak.changed})
                }).collect();
                let touch_id = mac_tools::touch_id_status(&SudoLocal).ok();
                json!({"tweaks":tweaks,"corrupt_journal":snapshot.corrupt_journal,
                    "touch_id":touch_id.map(|status| status == mac_tools::TouchIdStatus::Enabled)})
            }
            Input::Set { id, enabled } => {
                let Ok(_writer) = FINDER_WRITE.try_lock() else {
                    return error(Error::Busy);
                };
                let Some(tweak) = Tweak::ALL.into_iter().find(|tweak| tweak.id() == id) else {
                    return error("Unknown Finder setting.");
                };
                finder
                    .set(tweak, enabled)
                    .map_or_else(error, |()| json!(true))
            }
            Input::Undo => {
                let Ok(_writer) = FINDER_WRITE.try_lock() else {
                    return error(Error::Busy);
                };
                finder.undo_all().map_or_else(error, |report| {
                    json!({"restored":report.restored,"skipped":report.skipped,"failed":report.failed})
                })
            }
            Input::TouchId { .. } => unreachable!("touch ID is handled separately"),
        }
    }
}
