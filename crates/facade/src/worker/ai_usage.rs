use std::io;

use core_rules::ai_usage::{self, Account, TIMEOUT};
use serde::Deserialize;

use super::{jobs, serve::Control};

#[derive(Deserialize)]
struct Request {
    account: Account,
    now: i64,
}

pub(super) fn run(bytes: &[u8], control: &Control) -> io::Result<Vec<u8>> {
    let Request { account, now } = jobs::json(bytes)?;
    let cancel = control.cancellation_socket()?;
    let home = std::env::home_dir();
    let dirs = ai_usage::search_dirs(std::env::var_os("PATH"), home.as_deref());
    let report = ai_usage::fetch_with_cancel(
        &account,
        &dirs,
        home.as_deref(),
        TIMEOUT,
        now,
        Some(&cancel),
    )
    .map_err(io::Error::other)?;
    serde_json::to_vec(&report).map_err(io::Error::other)
}
