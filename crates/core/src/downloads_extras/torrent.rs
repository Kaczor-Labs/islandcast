//! Torrent input, session state, and default-handler ownership.

#[cfg(feature = "storage")]
use std::collections::BTreeMap;
use std::collections::HashSet;
use std::net::Ipv4Addr;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use sha1::{Digest, Sha1};
use thiserror::Error;
use url::Url;

use super::queue::http_url;
use super::shorten;
#[cfg(feature = "storage")]
use super::{Store, StoreError};

pub const METADATA_LIMIT: usize = 16 * 1024 * 1024;
const STALL_SECONDS: u64 = 10 * 60;
#[cfg(feature = "storage")]
const HANDLERS: &str = "torrent-handlers";

/// An interface with the macOS type and active IPv4 assigned to it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Interface {
    pub name: String,
    pub wifi: bool,
    pub hardware_port: String,
    pub addresses: Vec<Ipv4Addr>,
}

impl Interface {
    fn usable(&self) -> bool {
        !self.name.is_empty()
            && self.name.bytes().all(|byte| byte.is_ascii_alphanumeric())
            && self.addresses.iter().any(|ip| {
                !ip.is_unspecified()
                    && !ip.is_loopback()
                    && !ip.is_link_local()
                    && ip.octets()[0] < 224
            })
    }
}

/// Interface data shared by active bonded jobs for one second.
#[derive(Debug, Default)]
pub struct InterfaceSnapshot {
    scanned: Option<Instant>,
    interfaces: Vec<Interface>,
}

impl InterfaceSnapshot {
    /// Scans on demand and returns the latest snapshot without copying it.
    pub fn read(&mut self, now: Instant, scan: impl FnOnce() -> Vec<Interface>) -> &[Interface] {
        if self
            .scanned
            .is_none_or(|scanned| now.duration_since(scanned) >= Duration::from_secs(1))
        {
            self.interfaces = scan();
            self.scanned = Some(now);
        }
        &self.interfaces
    }
}

/// The fixed interfaces selected when an aria2 transfer starts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BondedPair {
    pub wifi: String,
    pub iphone: String,
}

impl BondedPair {
    /// Selects the first usable interface of each type in BSD-name order.
    pub fn select(interfaces: &[Interface]) -> Option<Self> {
        let wifi = interfaces
            .iter()
            .filter(|item| item.wifi && item.usable())
            .min_by_key(|item| &item.name)?;
        let phone = interfaces
            .iter()
            .filter(|item| {
                let port = item.hardware_port.to_ascii_lowercase();
                !item.wifi && item.usable() && port.contains("iphone") && port.contains("usb")
            })
            .min_by_key(|item| &item.name)?;
        Some(Self {
            wifi: wifi.name.clone(),
            iphone: phone.name.clone(),
        })
    }

    /// Reports whether both of the starting interfaces are still usable.
    pub fn is_live(&self, interfaces: &[Interface]) -> bool {
        let live = |name: &str| {
            interfaces
                .iter()
                .any(|item| item.name == name && item.usable())
        };
        live(&self.wifi) && live(&self.iphone)
    }

    /// Formats the selected interfaces as one aria2 argument.
    pub fn argument(&self) -> String {
        format!("--multiple-interface={},{}", self.wifi, self.iphone)
    }
}

/// One valid input received from the clipboard, picker, or macOS.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Input {
    Magnet(String),
    File(PathBuf),
    Remote(String),
}

impl Input {
    /// Parses one magnet, absolute file path, file URL or HTTP(S) torrent URL.
    pub fn parse(raw: &str) -> Option<Self> {
        let raw = raw.trim();
        if raw
            .get(..7)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case("magnet:"))
        {
            return Some(Self::Magnet(raw.into()));
        }
        let path = Path::new(raw);
        if path.is_absolute() && torrent_path(path) {
            return Some(Self::File(path.into()));
        }
        let url = Url::parse(raw).ok()?;
        if url.scheme() == "file" {
            let path = url.to_file_path().ok()?;
            return torrent_path(&path).then_some(Self::File(path));
        }
        http_url(raw)?;
        torrent_path(Path::new(url.path())).then(|| Self::Remote(raw.into()))
    }

    /// Extracts valid inputs in line order, skipping repeated exact lines.
    pub fn clipboard(text: &str) -> Vec<Self> {
        let mut seen = HashSet::new();
        text.lines()
            .map(str::trim)
            .filter(|line| seen.insert(*line))
            .filter_map(Self::parse)
            .collect()
    }
}

fn torrent_path(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("torrent"))
}

/// Verified BitTorrent identity and display name.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Metadata {
    pub hash: String,
    pub name: String,
}

fn magnet(raw: &str) -> Option<Metadata> {
    let url = Url::parse(raw).ok()?;
    if url.scheme() != "magnet" {
        return None;
    }
    let hash = url
        .query_pairs()
        .filter_map(|(key, value)| {
            if key != "xt"
                || !value
                    .get(..9)
                    .is_some_and(|p| p.eq_ignore_ascii_case("urn:btih:"))
            {
                return None;
            }
            let value = &value[9..];
            match value.len() {
                40 if value.bytes().all(|b| b.is_ascii_hexdigit()) => {
                    Some(value.to_ascii_lowercase())
                }
                32 => base32(value),
                _ => None,
            }
        })
        .next()?;
    let name = url
        .query_pairs()
        .find(|(key, value)| key == "dn" && !value.trim().is_empty())
        .map_or_else(|| hash.clone(), |(_, value)| value.into_owned());
    Some(Metadata { hash, name })
}

fn base32(input: &str) -> Option<String> {
    use std::fmt::Write as _;
    let mut buffer = 0u16;
    let mut bits = 0;
    let mut result = String::with_capacity(40);
    for byte in input.bytes().map(|b| b.to_ascii_uppercase()) {
        let value = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'2'..=b'7' => byte - b'2' + 26,
            _ => return None,
        };
        buffer = (buffer << 5) | u16::from(value);
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            let byte = (buffer >> bits) & 255;
            write!(&mut result, "{byte:02x}").ok()?;
        }
    }
    Some(result)
}

fn lower_hex(bytes: &[u8]) -> String {
    bytes
        .iter()
        .fold(String::with_capacity(bytes.len() * 2), |mut hex, byte| {
            hex.push(char::from(b"0123456789abcdef"[usize::from(byte >> 4)]));
            hex.push(char::from(b"0123456789abcdef"[usize::from(byte & 15)]));
            hex
        })
}

struct Bencode<'a> {
    bytes: &'a [u8],
    index: usize,
}

impl<'a> Bencode<'a> {
    fn take(&mut self, byte: u8) -> Option<()> {
        (*self.bytes.get(self.index)? == byte).then(|| self.index += 1)
    }

    fn through(&mut self, byte: u8) -> Option<&'a [u8]> {
        let rest = self.bytes.get(self.index..)?;
        let length = rest.iter().position(|&b| b == byte)?;
        self.index += length + 1;
        Some(&rest[..length])
    }

    fn string(&mut self) -> Option<&'a [u8]> {
        let number = self.through(b':')?;
        if number.is_empty()
            || (number[0] == b'0' && number.len() > 1)
            || !number.iter().all(u8::is_ascii_digit)
        {
            return None;
        }
        let length: usize = str::from_utf8(number).ok()?.parse().ok()?;
        let end = self.index.checked_add(length)?;
        let data = self.bytes.get(self.index..end)?;
        self.index = end;
        Some(data)
    }

    fn value(&mut self, depth: usize) -> Option<()> {
        if depth == 0 {
            return None;
        }
        match *self.bytes.get(self.index)? {
            b'i' => {
                self.index += 1;
                let number = self.through(b'e')?;
                let digits = number.strip_prefix(b"-").unwrap_or(number);
                if digits.is_empty()
                    || number == b"-0"
                    || (digits[0] == b'0' && digits.len() > 1)
                    || !digits.iter().all(u8::is_ascii_digit)
                    || str::from_utf8(number).ok()?.parse::<i64>().is_err()
                {
                    return None;
                }
            }
            b'd' | b'l' => {
                let dict = self.bytes[self.index] == b'd';
                self.index += 1;
                let mut keys = HashSet::new();
                while self.take(b'e').is_none() {
                    if dict && !keys.insert(self.string()?) {
                        return None;
                    }
                    self.value(depth - 1)?;
                }
            }
            b'0'..=b'9' => {
                self.string()?;
            }
            _ => return None,
        }
        Some(())
    }
}

/// Validates bencode within the metadata cap and hashes the exact encoded info dictionary.
pub fn metainfo(bytes: &[u8]) -> Option<Metadata> {
    if bytes.len() > METADATA_LIMIT {
        return None;
    }
    let mut bencode = Bencode { bytes, index: 0 };
    bencode.take(b'd')?;
    let mut info = None;
    let mut keys = HashSet::new();
    while bencode.take(b'e').is_none() {
        let key = bencode.string()?;
        if !keys.insert(key) {
            return None;
        }
        let start = bencode.index;
        bencode.value(64)?;
        if key == b"info" {
            if info.is_some() {
                return None;
            }
            info = Some(&bytes[start..bencode.index]);
        }
    }
    if bencode.index != bytes.len() {
        return None;
    }
    let info = info?;
    let hash = lower_hex(&Sha1::digest(info));
    let mut dict = Bencode {
        bytes: info,
        index: 0,
    };
    dict.take(b'd')?;
    let mut name = None;
    let mut utf8 = None;
    while dict.take(b'e').is_none() {
        let key = dict.string()?;
        if matches!(key, b"name" | b"name.utf-8")
            && dict.bytes.get(dict.index).is_some_and(u8::is_ascii_digit)
        {
            let value = dict.string()?;
            let parsed = str::from_utf8(value)
                .ok()
                .filter(|value| !value.trim().is_empty());
            if key == b"name.utf-8" {
                utf8 = parsed;
            } else {
                name = parsed;
            }
        } else {
            dict.value(64)?;
        }
    }
    let name = utf8.or(name).unwrap_or(&hash).to_owned();
    Some(Metadata { hash, name })
}

/// Typed torrent failure or skipped input.
#[derive(Clone, Debug, Error, PartialEq, Eq)]
pub enum Error {
    #[error("No usable torrent link or file was found.")]
    NoInput,
    #[error("The torrent engine is not running.")]
    Stopped,
    #[error("aria2c not found")]
    MissingTool,
    #[error("aria2c could not start.")]
    Start,
    #[error("aria2c stopped while downloading")]
    Exited,
    #[error("A torrent with that info hash is already active.")]
    Duplicate,
    #[error("No peers found in 10 minutes.")]
    Stalled,
    #[error("Islandcast could not become the default torrent app.")]
    Claim,
    #[error("{0}")]
    Transfer(String),
    #[error("{0}")]
    Rpc(String),
}

/// Data submitted to the aria2 session after validation.
#[derive(Clone, Debug)]
pub enum Transfer {
    Magnet(String),
    Metadata(Vec<u8>),
}

/// Status of an aria2 transfer at a single poll.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Sample {
    pub transferred: u64,
    pub total: u64,
    pub speed: u64,
    pub peers: u64,
    pub name: Option<String>,
    pub paths: Vec<PathBuf>,
    pub state: SampleState,
}

/// Validates a handoff without starting a torrent session.
pub fn prepare(
    input: &Input,
    read: impl FnOnce(&Input) -> Result<Vec<u8>, Error>,
) -> Result<(Metadata, Transfer), Error> {
    match input {
        Input::Magnet(raw) => Ok((
            magnet(raw).ok_or(Error::NoInput)?,
            Transfer::Magnet(raw.clone()),
        )),
        _ => {
            let bytes = read(input)?;
            Ok((
                metainfo(&bytes).ok_or(Error::NoInput)?,
                Transfer::Metadata(bytes),
            ))
        }
    }
}

/// Status kinds, including aria2's magnet metadata handoff.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum SampleState {
    #[default]
    Active,
    Follow(String),
    Finished,
    Failed(String),
    Cancelled,
}

/// The macOS torrent backend, one aria2 child per active session.
pub trait System {
    /// Reads a local or remote torrent file up to the metadata size limit.
    fn read(&mut self, input: &Input) -> Result<Vec<u8>, Error>;
    /// Starts the local engine, returning the pair selected at session start.
    fn start(&mut self) -> Result<Option<BondedPair>, Error>;
    /// Adds a verified input, stopping seeding upon completion.
    fn add(&mut self, transfer: &Transfer) -> Result<String, Error>;
    /// Returns status, with None for a transient untyped RPC error.
    fn sample(&mut self, gid: &str) -> Result<Option<Sample>, Error>;
    /// Cancels one transfer without removing partial files.
    fn cancel(&mut self, gid: &str);
    /// Releases an obsolete result from the engine.
    fn release(&mut self, gid: &str);
    /// Stops the session.
    fn stop(&mut self);
    /// Returns normalized Downloads paths it could quarantine or confirm as safe.
    fn quarantine(&mut self, paths: &[PathBuf]) -> Vec<PathBuf>;
    /// Checks the original interface pair for the current progress mark.
    fn pair_is_live(&self, pair: &BondedPair) -> bool;
}

/// The stable identity of a torrent row within one app session.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Id(u64);

/// The launcher and Settings state for a torrent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum State {
    FindingPeers,
    Downloading,
    Finished,
    Failed(Error),
    Cancelled,
}

impl State {
    /// Reports whether Cancel can still affect this transfer.
    pub fn active(&self) -> bool {
        matches!(self, Self::FindingPeers | Self::Downloading)
    }
}

/// A Settings row ordered by submission, newest first.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Job {
    pub id: Id,
    pub input: Input,
    pub metadata: Metadata,
    pub state: State,
    pub transferred: u64,
    pub total: u64,
    pub speed: u64,
    pub paths: Vec<PathBuf>,
    pub bonded: bool,
    gid: Option<String>,
    last_activity: u64,
}

impl Job {
    /// Returns a rounded-down ETA in seconds when bytes and speed are known.
    pub fn eta(&self) -> Option<u64> {
        (self.total > self.transferred && self.speed > 0)
            .then(|| (self.total - self.transferred) / self.speed)
    }
}

/// A one-time torrent result and optional real Finder target.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Notice {
    pub text: String,
    pub reveal: Option<PathBuf>,
    pub failure: bool,
}

/// Combined active torrent activity for the island.
#[derive(Clone, Debug, PartialEq)]
pub struct Activity {
    pub title: String,
    pub fraction: Option<f64>,
    pub bytes_per_second: u64,
    pub eta: Option<u64>,
    pub finding_peers: bool,
    pub bonded: bool,
}

/// Session history and engine lifetime owned by the launcher.
#[derive(Debug, Default)]
pub struct Torrents {
    next_id: u64,
    jobs: Vec<Job>,
    running: bool,
    bonded: Option<BondedPair>,
}

impl Torrents {
    /// Lists the session's torrent rows newest first.
    pub fn list(&self) -> impl Iterator<Item = &Job> {
        self.jobs.iter().rev()
    }

    /// Validates inputs and submits usable torrents while the feature is enabled.
    pub fn submit(
        &mut self,
        system: &mut impl System,
        inputs: &[Input],
        enabled: bool,
        now: u64,
    ) -> Result<Vec<Notice>, Error> {
        if !enabled {
            return Err(Error::Stopped);
        }
        let mut accepted = 0;
        let mut notices = Vec::new();
        for input in inputs {
            let Ok((metadata, transfer)) = prepare(input, |input| system.read(input)) else {
                continue;
            };
            accepted += 1;
            let gid = if self
                .jobs
                .iter()
                .any(|job| job.state.active() && job.metadata.hash == metadata.hash)
            {
                Err(Error::Duplicate)
            } else {
                self.add(system, &transfer)
            };
            let (state, gid) = match gid {
                Ok(gid) => (State::FindingPeers, Some(gid)),
                Err(error) => {
                    notices.push(failed(&metadata.name, &error));
                    (State::Failed(error), None)
                }
            };
            self.next_id += 1;
            self.jobs.push(Job {
                id: Id(self.next_id),
                metadata,
                input: input.clone(),
                state,
                gid,
                transferred: 0,
                total: 0,
                speed: 0,
                paths: Vec::new(),
                bonded: self.bonded.is_some(),
                last_activity: now,
            });
        }
        self.stop_if_idle(system);
        if accepted == 0 {
            Err(Error::NoInput)
        } else {
            Ok(notices)
        }
    }

    fn add(&mut self, system: &mut impl System, transfer: &Transfer) -> Result<String, Error> {
        if !self.running {
            self.bonded = system.start()?;
            self.running = true;
        }
        system.add(transfer)
    }

    /// Polls only active work and emits each newly finished or failed notice once.
    pub fn poll(&mut self, system: &mut impl System, now: u64) -> Vec<Notice> {
        let mut notices = Vec::new();
        let bonded = self
            .bonded
            .as_ref()
            .is_some_and(|pair| system.pair_is_live(pair));
        for job in self.jobs.iter_mut().filter(|job| job.state.active()) {
            job.bonded = bonded;
            let Some(gid) = job.gid.as_ref() else {
                continue;
            };
            let sample = match system.sample(gid) {
                Ok(Some(sample)) => sample,
                Ok(None) if now.saturating_sub(job.last_activity) < STALL_SECONDS => continue,
                other => {
                    let error = other.err().unwrap_or(Error::Stalled);
                    if matches!(error, Error::Rpc(_) | Error::Stalled) {
                        system.cancel(gid);
                        system.release(gid);
                    }
                    notices.push(failed(&job.metadata.name, &error));
                    job.state = State::Failed(error);
                    job.bonded = false;
                    job.speed = 0;
                    continue;
                }
            };
            if let SampleState::Follow(next) = sample.state {
                system.release(gid);
                job.gid = Some(next);
                job.last_activity = now;
                continue;
            }
            if let Some(name) = sample.name.filter(|name| !name.is_empty()) {
                job.metadata.name = name;
            }
            if sample.transferred > job.transferred || sample.peers > 0 {
                job.last_activity = now;
            }
            job.transferred = sample.transferred;
            job.total = sample.total;
            job.speed = sample.speed;
            let name = shorten(&job.metadata.name, 40);
            match sample.state {
                SampleState::Follow(_) => unreachable!("the metadata handoff is already handled"),
                SampleState::Finished => {
                    if !sample.paths.is_empty() {
                        job.paths = system.quarantine(&sample.paths);
                    }
                    job.state = State::Finished;
                    notices.push(Notice {
                        text: format!("{name} finished"),
                        failure: false,
                        reveal: job.paths.first().cloned(),
                    });
                }
                SampleState::Failed(reason) => {
                    let error = Error::Transfer(reason);
                    notices.push(failed(&name, &error));
                    job.state = State::Failed(error);
                }
                SampleState::Cancelled => job.state = State::Cancelled,
                SampleState::Active if now.saturating_sub(job.last_activity) >= STALL_SECONDS => {
                    system.cancel(gid);
                    notices.push(failed(&name, &Error::Stalled));
                    job.state = State::Failed(Error::Stalled);
                }
                SampleState::Active => {
                    job.state = if sample.transferred > 0 || sample.peers > 0 {
                        State::Downloading
                    } else {
                        State::FindingPeers
                    };
                }
            }
            if !job.state.active() {
                system.release(gid);
                job.bonded = false;
                job.speed = 0;
            }
        }
        self.stop_if_idle(system);
        notices
    }

    /// Cancels an active row, preserving partial files.
    pub fn cancel(&mut self, system: &mut impl System, id: Id) {
        if let Some(job) = self
            .jobs
            .iter_mut()
            .find(|job| job.id == id && job.state.active())
        {
            if let Some(gid) = &job.gid {
                system.cancel(gid);
                system.release(gid);
            }
            job.state = State::Cancelled;
            job.speed = 0;
            job.bonded = false;
        }
        self.stop_if_idle(system);
    }

    /// Cancels all active jobs and stops the local engine.
    pub fn cancel_all(&mut self, system: &mut impl System) {
        let ids: Vec<_> = self
            .jobs
            .iter()
            .filter(|job| job.state.active())
            .map(|job| job.id)
            .collect();
        for id in ids {
            self.cancel(system, id);
        }
    }

    /// Replaces a failed or cancelled row with a new submission from the original input.
    pub fn retry(
        &mut self,
        system: &mut impl System,
        id: Id,
        enabled: bool,
        now: u64,
    ) -> Result<Vec<Notice>, Error> {
        let Some(index) = self.jobs.iter().position(|job| {
            job.id == id && matches!(job.state, State::Failed(_) | State::Cancelled)
        }) else {
            return Ok(Vec::new());
        };
        let input = self.jobs[index].input.clone();
        let notices = self.submit(system, &[input], enabled, now)?;
        self.jobs.remove(index);
        Ok(notices)
    }

    /// Dismisses a terminal row without removing files.
    pub fn dismiss(&mut self, id: Id) {
        self.jobs.retain(|job| job.id != id || job.state.active());
    }

    /// Summarizes current active downloads with byte-weighted progress.
    pub fn activity(&self) -> Option<Activity> {
        let jobs: Vec<_> = self.jobs.iter().filter(|job| job.state.active()).collect();
        let first = jobs.first()?;
        let title = if jobs.len() == 1 {
            shorten(&first.metadata.name, 40)
        } else {
            format!("{} torrents", jobs.len())
        };
        let total: u128 = jobs.iter().map(|job| u128::from(job.total)).sum();
        let done: u128 = jobs
            .iter()
            .map(|job| u128::from(job.transferred.min(job.total)))
            .sum();
        Some(Activity {
            title,
            fraction: (total > 0).then(|| (done as f64) / (total as f64)),
            bytes_per_second: jobs
                .iter()
                .fold(0u64, |sum, job| sum.saturating_add(job.speed)),
            eta: jobs.iter().filter_map(|job| job.eta()).max(),
            finding_peers: jobs.iter().all(|job| job.state == State::FindingPeers),
            bonded: jobs.iter().any(|job| job.bonded),
        })
    }

    fn stop_if_idle(&mut self, system: &mut impl System) {
        if self.running && !self.jobs.iter().any(|job| job.state.active()) {
            system.stop();
            self.running = false;
            self.bonded = None;
        }
    }
}

fn failed(name: &str, error: &Error) -> Notice {
    Notice {
        text: format!("{} · {error}", shorten(name, 40)),
        reveal: None,
        failure: true,
    }
}

/// The two launch associations handled independently by the torrent feature.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
pub enum Association {
    Magnet,
    TorrentFile,
}

/// A Launch Services candidate and its optional localized display name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Handler {
    pub bundle_id: String,
    pub name: Option<String>,
}

/// Launch Services operations used to claim and restore associations.
pub trait Associations {
    /// Reads the current handler, when present.
    fn current(&self, association: Association) -> Option<Handler>;
    /// Lists installed candidates in system order.
    fn candidates(&self, association: Association) -> Vec<Handler>;
    /// Sets the handler and reports if macOS declined the change.
    fn set(&mut self, association: Association, bundle_id: &str) -> Result<(), Error>;
}

#[cfg(feature = "storage")]
#[derive(Default, Deserialize, Serialize)]
struct HandlerRecord {
    previous: BTreeMap<Association, Option<String>>,
}

#[cfg(feature = "storage")]
/// Claims each torrent association once, recording the prior holder before the write.
pub fn claim(
    store: &mut Store,
    system: &mut impl Associations,
    own_id: &str,
    has_aria2: bool,
) -> Result<(), HandlerError> {
    // Without aria2 nothing could start the download, so links stay with their app
    // (Tinycast/Features/…/Downloads/Model/TorrentDefaultPolicy.swift:31).
    if !has_aria2 {
        return Ok(());
    }
    let mut error = None;
    for association in [Association::Magnet, Association::TorrentFile] {
        let previous = system.current(association).map(|handler| handler.bundle_id);
        let fresh = store.update::<HandlerRecord, _>(HANDLERS, |record| {
            use std::collections::btree_map::Entry;
            if let Entry::Vacant(entry) = record.previous.entry(association) {
                entry.insert(previous.clone());
                return Ok(true);
            }
            Ok(false)
        })?;
        if fresh
            && previous.as_deref() != Some(own_id)
            && let Err(failure) = system.set(association, own_id)
        {
            error = Some(failure);
        }
    }
    error.map_or(Ok(()), |error| Err(error.into()))
}

#[cfg(feature = "storage")]
/// Restores only associations still owned by this app and retains refused restores for retry.
pub fn restore(
    store: &mut Store,
    system: &mut impl Associations,
    own_id: &str,
) -> Result<(), HandlerError> {
    let record = store.read::<HandlerRecord>(HANDLERS)?.unwrap_or_default();
    let mut error = None;
    for (association, previous) in record.previous {
        if system
            .current(association)
            .is_some_and(|handler| handler.bundle_id == own_id)
        {
            let candidates = system.candidates(association);
            let mut candidates = candidates
                .iter()
                .filter(|candidate| candidate.bundle_id != own_id);
            let original = previous.as_deref().and_then(|id| {
                candidates
                    .clone()
                    .find(|candidate| candidate.bundle_id == id)
            });
            if let Some(target) = original.or_else(|| candidates.next())
                && let Err(failure) = system.set(association, &target.bundle_id)
            {
                error = Some(failure);
                continue;
            }
        }
        store.update::<HandlerRecord, _>(HANDLERS, |record| {
            record.previous.remove(&association);
            Ok(())
        })?;
    }
    error.map_or(Ok(()), |error| Err(error.into()))
}

/// Returns deduplicated descriptions of the current magnet and torrent-file handlers.
pub fn handler_names(system: &impl Associations) -> Vec<String> {
    let mut seen = HashSet::new();
    [Association::Magnet, Association::TorrentFile]
        .into_iter()
        .filter_map(|association| system.current(association))
        .filter(|handler| seen.insert(handler.bundle_id.clone()))
        .map(|handler| handler.name.unwrap_or(handler.bundle_id))
        .collect()
}

#[cfg(feature = "storage")]
/// A saved association record or Launch Services failure.
#[derive(Debug, Error)]
pub enum HandlerError {
    #[error(transparent)]
    Store(#[from] StoreError),
    #[error(transparent)]
    Platform(#[from] Error),
}

#[cfg(all(test, feature = "storage"))]
mod tests {
    use super::*;

    const MAGNET: &str = "magnet:?xt=urn:btih:C12FE1C06BBA254A9DC9F519B335AA7C1367A88A&dn=Big+Buck";

    #[test]
    fn exact_info_bytes_and_base32_identify_the_same_contents() {
        let info = format!(
            "d6:lengthi5e4:name5:a.txt12:piece lengthi16384e6:pieces20:{}e",
            "x".repeat(20)
        );
        let input = format!("d8:announce14:http://a/b/ann4:info{info}e");
        assert_eq!(
            metainfo(input.as_bytes()).unwrap(),
            Metadata {
                hash: "0aed067d7c18858488c371d1434c2fa4aee0699a".into(),
                name: "a.txt".into(),
            }
        );
        for data in [
            b"d4:infoi1ee".as_slice(),
            b"d4:infod1:ai1e1:ai2eee",
            b"d4:infod1:ai999999999999999999999eeee",
            b"d4:infodee junk",
        ] {
            assert!(metainfo(data).is_none());
        }
        let base32 = "magnet:?xt=urn:btih:YEX6DQDLXISUVHOJ6UM3GNNKPQJWPKEK";
        assert_eq!(magnet(MAGNET).unwrap().hash, magnet(base32).unwrap().hash);
        assert_eq!(magnet(MAGNET).unwrap().name, "Big Buck");
        assert!(magnet("magnet:?xt=urn:btih:123").is_none());
        assert_eq!(Input::clipboard(" /tmp/x.TORRENT \nhttps://example.com/a.torrent\n/tmp/x.TORRENT\nfile:///tmp/b.TORRENT\nftp://example.com/a.torrent").len(), 3);
    }

    #[derive(Default)]
    struct Fake {
        starts: usize,
        stops: usize,
        sample: Option<Sample>,
        ids: Vec<String>,
        cancelled: Vec<String>,
        released: Vec<String>,
    }
    impl System for Fake {
        fn read(&mut self, _input: &Input) -> Result<Vec<u8>, Error> {
            Err(Error::NoInput)
        }
        fn start(&mut self) -> Result<Option<BondedPair>, Error> {
            self.starts += 1;
            Ok(None)
        }
        fn add(&mut self, _transfer: &Transfer) -> Result<String, Error> {
            Ok("meta".into())
        }
        fn sample(&mut self, gid: &str) -> Result<Option<Sample>, Error> {
            self.ids.push(gid.into());
            Ok(self.sample.take())
        }
        fn cancel(&mut self, gid: &str) {
            self.cancelled.push(gid.into());
        }
        fn release(&mut self, gid: &str) {
            self.released.push(gid.into());
        }
        fn stop(&mut self) {
            self.stops += 1;
        }
        fn quarantine(&mut self, paths: &[PathBuf]) -> Vec<PathBuf> {
            paths
                .iter()
                .filter(|path| path.starts_with("/downloads"))
                .cloned()
                .collect()
        }
        fn pair_is_live(&self, _pair: &BondedPair) -> bool {
            false
        }
    }

    #[test]
    fn missing_rpc_status_releases_stalled_transfer() {
        let mut session = Torrents::default();
        let mut fake = Fake::default();
        session
            .submit(&mut fake, &Input::clipboard(MAGNET), true, 10)
            .unwrap();
        assert!(session.poll(&mut fake, 609).is_empty());
        assert_eq!(session.poll(&mut fake, 610).len(), 1);
        assert!(session.activity().is_none());
        assert_eq!(fake.cancelled, ["meta"]);
        assert_eq!(fake.stops, 1);
    }

    #[test]
    fn obsolete_magnet_metadata_and_terminal_results_are_released() {
        let mut session = Torrents::default();
        let mut fake = Fake::default();
        session
            .submit(&mut fake, &Input::clipboard(MAGNET), true, 0)
            .unwrap();
        fake.sample = Some(Sample {
            state: SampleState::Follow("real".into()),
            ..Sample::default()
        });
        session.poll(&mut fake, 1);
        assert_eq!(fake.released, ["meta"]);
        fake.sample = Some(Sample {
            state: SampleState::Finished,
            ..Sample::default()
        });
        session.poll(&mut fake, 2);
        assert_eq!(fake.released, ["meta", "real"]);
    }

    #[test]
    fn session_handles_duplicate_hash_handoff_stalls_and_retry() {
        let mut session = Torrents::default();
        let mut fake = Fake::default();
        let inputs = Input::clipboard(MAGNET);
        assert_eq!(
            session.submit(&mut fake, &inputs, false, 0),
            Err(Error::Stopped)
        );
        session.submit(&mut fake, &inputs, true, 0).unwrap();
        assert!(session.submit(&mut fake, &inputs, true, 0).unwrap()[0].failure);
        assert_eq!(fake.starts, 1);
        assert!(session.activity().unwrap().finding_peers);
        fake.sample = Some(Sample {
            state: SampleState::Follow("real".into()),
            ..Sample::default()
        });
        assert!(session.poll(&mut fake, 1).is_empty());
        fake.sample = Some(Sample::default());
        let notices = session.poll(&mut fake, 601);
        assert!(notices[0].text.contains("No peers found"));
        assert_eq!(fake.cancelled, ["real"]);
        assert_eq!(fake.stops, 1);
        let id = session.list().next().unwrap().id;
        session.retry(&mut fake, id, true, 602).unwrap();
        fake.sample = Some(Sample {
            state: SampleState::Finished,
            paths: vec!["/tmp/outside".into(), "/downloads/file".into()],
            ..Sample::default()
        });
        let result = session.poll(&mut fake, 603);
        assert_eq!(
            result[0].reveal.as_deref(),
            Some(Path::new("/downloads/file"))
        );
        assert!(session.poll(&mut fake, 604).is_empty());
        assert_eq!(fake.starts, 2);
        assert_eq!(fake.stops, 2);
    }

    #[test]
    fn interface_snapshot_reuses_results_until_the_next_second() {
        use std::time::{Duration, Instant};
        let mut snapshot = InterfaceSnapshot::default();
        let now = Instant::now();
        let interface = || Interface {
            name: "en0".into(),
            wifi: true,
            hardware_port: "Wi-Fi".into(),
            addresses: vec![],
        };
        assert_eq!(snapshot.read(now, || vec![interface()])[0].name, "en0");
        assert_eq!(
            snapshot.read(now + Duration::from_millis(999), || panic!(
                "rescanned too soon"
            ))[0]
                .name,
            "en0"
        );
        assert!(
            snapshot
                .read(now + Duration::from_secs(1), Vec::new)
                .is_empty()
        );
    }

    #[test]
    fn selects_only_usable_wifi_and_usb_iphone_interfaces() {
        let item = |name: &str, wifi, port: &str, address: &str| Interface {
            name: name.into(),
            wifi,
            hardware_port: port.into(),
            addresses: vec![address.parse().unwrap()],
        };
        let mut adapters = vec![
            item("en8", false, "iPhone USB", "172.20.10.2"),
            item("en2", false, "iPhone USB", "169.254.1.1"),
            item("en3", false, "iPhone Bluetooth", "172.20.1.3"),
            item("en4", true, "Wi-Fi", "192.168.1.4"),
            item("en0", true, "Wi-Fi", "192.168.1.2"),
        ];
        let pair = BondedPair::select(&adapters).unwrap();
        assert_eq!(pair.argument(), "--multiple-interface=en0,en8");
        adapters.remove(0);
        assert!(!pair.is_live(&adapters));
        assert!(BondedPair::select(&adapters).is_none());
    }

    struct FakeHandlers(BTreeMap<Association, String>);
    impl Associations for FakeHandlers {
        fn current(&self, association: Association) -> Option<Handler> {
            self.0.get(&association).map(|id| Handler {
                bundle_id: id.clone(),
                name: None,
            })
        }
        fn candidates(&self, _association: Association) -> Vec<Handler> {
            ["original", "alternative", "own"]
                .into_iter()
                .map(|id| Handler {
                    bundle_id: id.into(),
                    name: None,
                })
                .collect()
        }
        fn set(&mut self, association: Association, id: &str) -> Result<(), Error> {
            self.0.insert(association, id.into());
            Ok(())
        }
    }

    #[test]
    fn restore_keeps_an_external_reassignment_and_finds_an_alternative() {
        let mut store = Store::memory();
        let mut system = FakeHandlers(BTreeMap::from([
            (Association::Magnet, "gone".into()),
            (Association::TorrentFile, "original".into()),
        ]));
        claim(&mut store, &mut system, "own", true).unwrap();
        assert_eq!(handler_names(&system), ["own"]);
        system.set(Association::TorrentFile, "external").unwrap();
        claim(&mut store, &mut system, "own", true).unwrap();
        restore(&mut store, &mut system, "own").unwrap();
        assert_eq!(handler_names(&system), ["original", "external"]);
    }

    #[test]
    fn claim_waits_for_aria2() {
        let mut store = Store::memory();
        let mut system = FakeHandlers(BTreeMap::from([
            (Association::Magnet, "browser".into()),
            (Association::TorrentFile, "client".into()),
        ]));
        claim(&mut store, &mut system, "own", false).unwrap();
        assert_eq!(handler_names(&system), ["browser", "client"]);
        claim(&mut store, &mut system, "own", true).unwrap();
        assert_eq!(handler_names(&system), ["own"]);
    }
}
