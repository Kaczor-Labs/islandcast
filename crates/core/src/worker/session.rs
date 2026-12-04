use std::io;

use super::frame::invalid;
use super::{Frame, MAX_PAYLOAD, Message};

/// Validates both directions of one job, including question/answer pairing.
#[derive(Debug)]
pub struct Flow {
    job: u64,
    host_sequence: u64,
    worker_sequence: u64,
    question: Option<u64>,
    cancelled: bool,
    terminal: bool,
}

impl Flow {
    /// Starts a conversation for a caller-assigned job ID.
    pub fn new(job: u64) -> Self {
        Self {
            job,
            host_sequence: 0,
            worker_sequence: 0,
            question: None,
            cancelled: false,
            terminal: false,
        }
    }

    /// Records a valid host frame without changing state on rejection.
    ///
    /// # Errors
    /// Rejects unexpected messages, jobs and sequences.
    pub fn host(&mut self, frame: &Frame) -> io::Result<()> {
        self.check(frame, self.host_sequence)?;
        match frame.message {
            Message::Start if self.host_sequence == 0 => {}
            Message::Answer
                if !self.cancelled
                    && self
                        .question
                        .is_some_and(|id| frame.payload.starts_with(&id.to_be_bytes())) =>
            {
                self.question = None
            }
            Message::Cancel if self.host_sequence != 0 && !self.cancelled => self.cancelled = true,
            _ => return Err(invalid("unexpected host message")),
        }
        self.host_sequence = frame.sequence;
        Ok(())
    }

    /// Records a valid worker frame without changing state on rejection.
    ///
    /// # Errors
    /// Rejects unexpected messages, jobs and sequences.
    pub fn worker(&mut self, frame: &Frame) -> io::Result<()> {
        self.check(frame, self.worker_sequence)?;
        match frame.message {
            Message::Hello if self.host_sequence != 0 && self.worker_sequence == 0 => {}
            Message::Progress if self.worker_sequence != 0 => {}
            Message::Question if self.worker_sequence != 0 && self.question.is_none() => {
                self.question = Some(frame.sequence);
            }
            Message::Done if self.worker_sequence != 0 && self.question.is_none() => {
                self.terminal = true;
            }
            Message::Error if self.worker_sequence != 0 => self.terminal = true,
            _ => return Err(invalid("unexpected worker message")),
        }
        self.worker_sequence = frame.sequence;
        Ok(())
    }

    fn check(&self, frame: &Frame, last: u64) -> io::Result<()> {
        frame.validate()?;
        if self.terminal || frame.job != self.job || last.checked_add(1) != Some(frame.sequence) {
            return Err(invalid("worker job, sequence or terminal state mismatch"));
        }
        Ok(())
    }
}

/// A bounded reply queue with one replaceable progress slot and one terminal slot.
#[derive(Debug, Default)]
pub struct Replies {
    progress: Option<Vec<u8>>,
    terminal: Option<(Message, Vec<u8>)>,
    finished: bool,
}

impl Replies {
    /// Keeps the latest progress until the writer can take it.
    pub fn progress(&mut self, bytes: Vec<u8>) -> bool {
        if self.finished || bytes.len() > MAX_PAYLOAD {
            return false;
        }
        self.progress = Some(bytes);
        true
    }

    /// Seals the queue with its only terminal reply.
    pub fn finish(&mut self, result: Result<Vec<u8>, Vec<u8>>) -> bool {
        if self.finished {
            return false;
        }
        self.finished = true;
        self.terminal = Some(match result {
            Ok(bytes) if bytes.len() <= MAX_PAYLOAD => (Message::Done, bytes),
            Err(bytes) if bytes.len() <= MAX_PAYLOAD => (Message::Error, bytes),
            _ => (
                Message::Error,
                b"worker result exceeds the frame limit".to_vec(),
            ),
        });
        true
    }

    /// Drains pending progress before the terminal reply.
    pub fn take(&mut self) -> Option<(Message, Vec<u8>)> {
        self.progress
            .take()
            .map(|bytes| (Message::Progress, bytes))
            .or_else(|| self.terminal.take())
    }
}
