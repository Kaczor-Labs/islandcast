use std::io;
use std::sync::Arc;

use core_rules::taildrop::{Failure, parse_devices};
use islandcast_mac::taildrop::{Cancellation, send_in_worker};
use serde::Deserialize;

use super::jobs::{absolute, json};
use super::serve::Control;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    op: String,
    device: String,
    cli: Option<String>,
}

pub(super) fn run(bytes: &[u8], control: &Control) -> io::Result<Vec<u8>> {
    let Request { op, device, cli } = json(bytes)?;
    if op != "taildrop" || device.lines().count() != 1 {
        return Err(io::Error::from(io::ErrorKind::InvalidInput));
    }
    if let Some(cli) = &cli {
        absolute(cli.as_ref())?;
    }
    let device = parse_devices(&device)
        .pop()
        .ok_or_else(|| io::Error::other(Failure::DeviceGone))?;
    let cancel = Arc::new(Cancellation::in_worker());
    let signal = Arc::clone(&cancel);
    control.on_stop(move || signal.cancel());
    let count = send_in_worker(
        &cancel,
        &device,
        cli.as_deref(),
        || {
            let answer = control
                .ask(br#"{"question":"finder_selection"}"#.to_vec())
                .map_err(|_| Failure::Cancelled)?;
            serde_json::from_slice::<Option<Vec<String>>>(&answer)
                .map_err(|_| Failure::Tool)?
                .ok_or(Failure::FinderAutomation)
        },
        |done, total| {
            control.progress(
                serde_json::json!({ "sent": done, "total": total })
                    .to_string()
                    .into_bytes(),
            );
        },
    )
    .map_err(io::Error::other)?;
    Ok(serde_json::json!({ "sent": count })
        .to_string()
        .into_bytes())
}
