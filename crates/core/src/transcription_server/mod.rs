// Ported from the Tinycast fork, Tinycast/Features/DictationSharing/Model/
// DictationServerClients.swift and DictationServerQueue.swift, and Service/DictationServer.swift,
// commit fa0347111a49e004c6fe2ea2f0491eb41c5d1b1b, AGPL-3.0-or-later.

mod http;
mod upload;

use std::collections::VecDeque;
use std::fs::{self, File};
use std::io;
use std::path::Path;
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::speech::Busy;

pub use http::{
    CONTINUE, MAX_BODY, MAX_FILE, MAX_HEAD, Request, Response, read_request,
    read_request_with_token,
};
pub use upload::{Format, Upload, check_duration};

pub const DEFAULT_PORT: u16 = 8178;
pub const MAX_CLIENTS: usize = 8;
pub const HEAD_DEADLINE: Duration = Duration::from_secs(5);
pub const READ_DEADLINE: Duration = Duration::from_secs(30);

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct Preferences {
    pub enabled: bool,
    pub port: u16,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            enabled: false,
            port: DEFAULT_PORT,
        }
    }
}

impl Preferences {
    pub const FILE_NAME: &str = "transcription-sharing.json";

    pub fn parse_port(input: &str) -> Option<u16> {
        input.trim().parse().ok().filter(|port| *port >= 1024)
    }

    pub fn load(folder: &Path) -> Self {
        File::open(folder.join(Self::FILE_NAME))
            .ok()
            .and_then(|file| serde_json::from_reader::<_, Self>(file).ok())
            .filter(|preferences| preferences.port >= 1024)
            .unwrap_or_default()
    }

    pub fn save(self, folder: &Path) -> io::Result<()> {
        if self.port < 1024 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "invalid transcription port",
            ));
        }
        fs::create_dir_all(folder)?;
        let mut staged = tempfile::NamedTempFile::new_in(folder)?;
        serde_json::to_writer(&mut staged, &self)?;
        staged.persist(folder.join(Self::FILE_NAME))?;
        Ok(())
    }

    pub fn base_url(self) -> String {
        format!("http://127.0.0.1:{}/v1", self.port)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum QueueError {
    Full,
    Closed,
}

impl From<Busy> for Response {
    fn from(_: Busy) -> Self {
        Self::busy()
    }
}

#[derive(Debug)]
pub(crate) struct Pending<T>(VecDeque<T>);

impl<T> Default for Pending<T> {
    fn default() -> Self {
        Self(VecDeque::new())
    }
}

impl<T> Pending<T> {
    pub(crate) fn push(&mut self, job: T) -> Result<(), T> {
        if self.0.len() == MAX_CLIENTS {
            return Err(job);
        }
        self.0.push_back(job);
        Ok(())
    }

    pub(crate) fn front(&self) -> Option<&T> {
        self.0.front()
    }

    pub(crate) fn pop(&mut self) -> Option<T> {
        self.0.pop_front()
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub(crate) fn remove(&mut self, matches: impl FnMut(&T) -> bool) -> Option<T> {
        let index = self.0.iter().position(matches)?;
        self.0.remove(index)
    }
}

#[derive(Debug)]
struct Waiting<T> {
    closed: bool,
    jobs: Pending<T>,
}

/// One worker takes validated uploads in order. Cancellation can withdraw a waiting upload.
#[derive(Debug)]
pub struct Queue<T> {
    waiting: Mutex<Waiting<T>>,
    ready: Condvar,
}

impl<T> Default for Queue<T> {
    fn default() -> Self {
        Self {
            waiting: Mutex::new(Waiting {
                closed: false,
                jobs: Pending::default(),
            }),
            ready: Condvar::new(),
        }
    }
}

impl<T> Queue<T> {
    pub fn submit(&self, job: T) -> Result<(), QueueError> {
        let mut waiting = self.waiting.lock().expect("transcription queue poisoned");
        if waiting.closed {
            return Err(QueueError::Closed);
        }
        if let Err(job) = waiting.jobs.push(job) {
            drop(waiting);
            drop(job);
            return Err(QueueError::Full);
        }
        self.ready.notify_one();
        Ok(())
    }

    pub fn receive(&self) -> Option<T> {
        let waiting = self.waiting.lock().expect("transcription queue poisoned");
        let mut waiting = self
            .ready
            .wait_while(waiting, |waiting| {
                !waiting.closed && waiting.jobs.is_empty()
            })
            .expect("transcription queue poisoned");
        waiting.jobs.pop()
    }

    pub fn remove(&self, matches: impl FnMut(&T) -> bool) {
        let job = {
            let mut waiting = self.waiting.lock().expect("transcription queue poisoned");
            waiting.jobs.remove(matches)
        };
        drop(job);
    }

    pub fn close(&self) {
        let jobs = {
            let mut waiting = self.waiting.lock().expect("transcription queue poisoned");
            waiting.closed = true;
            self.ready.notify_all();
            std::mem::take(&mut waiting.jobs)
        };
        drop(jobs);
    }
}

#[derive(Debug)]
struct Slots<T> {
    closed: bool,
    live: [Option<T>; MAX_CLIENTS],
}

#[derive(Debug)]
pub struct Clients<T>(Arc<Mutex<Slots<T>>>);

impl<T> Default for Clients<T> {
    fn default() -> Self {
        Self(Arc::new(Mutex::new(Slots {
            closed: false,
            live: std::array::from_fn(|_| None),
        })))
    }
}

impl<T> Clone for Clients<T> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl<T> Clients<T> {
    pub fn admit(&self, value: T) -> Option<Client<T>> {
        let mut slots = self.0.lock().expect("client slots poisoned");
        if slots.closed {
            return None;
        }
        let index = slots.live.iter().position(Option::is_none)?;
        slots.live[index] = Some(value);
        Some(Client {
            clients: self.clone(),
            index,
        })
    }

    pub fn close(&self, mut close: impl FnMut(&T)) {
        let live = {
            let mut slots = self.0.lock().expect("client slots poisoned");
            slots.closed = true;
            std::mem::replace(&mut slots.live, std::array::from_fn(|_| None))
        };
        live.iter().flatten().for_each(&mut close);
    }
}

/// Keeps a connection counted until its reply finishes or the peer leaves.
#[derive(Debug)]
pub struct Client<T> {
    clients: Clients<T>,
    index: usize,
}

impl<T> Drop for Client<T> {
    fn drop(&mut self) {
        self.clients.0.lock().expect("client slots poisoned").live[self.index] = None;
    }
}

#[cfg(test)]
mod tests;
