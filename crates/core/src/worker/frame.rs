use std::io::{self, ErrorKind, Read, Write};

const VERSION: u8 = 1;
const HEADER: usize = 18;

/// Maximum number of bytes after the version, message, job ID and sequence.
pub const MAX_PAYLOAD: usize = 64 * 1024;

/// Selects a worker's job handler.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum Kind {
    Index = 1,
    Speech = 2,
    Web = 3,
    Media = 4,
    Tools = 5,
}

impl TryFrom<u8> for Kind {
    type Error = io::Error;

    fn try_from(value: u8) -> io::Result<Self> {
        match value {
            1 => Ok(Self::Index),
            2 => Ok(Self::Speech),
            3 => Ok(Self::Web),
            4 => Ok(Self::Media),
            5 => Ok(Self::Tools),
            _ => Err(invalid("unknown worker kind")),
        }
    }
}

/// Identifies a frame's role in the conversation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum Message {
    Hello = 1,
    Start = 2,
    Progress = 3,
    Question = 4,
    Answer = 5,
    Cancel = 6,
    Done = 7,
    Error = 8,
}

impl TryFrom<u8> for Message {
    type Error = io::Error;

    fn try_from(value: u8) -> io::Result<Self> {
        match value {
            1 => Ok(Self::Hello),
            2 => Ok(Self::Start),
            3 => Ok(Self::Progress),
            4 => Ok(Self::Question),
            5 => Ok(Self::Answer),
            6 => Ok(Self::Cancel),
            7 => Ok(Self::Done),
            8 => Ok(Self::Error),
            _ => Err(invalid("unknown worker message")),
        }
    }
}

/// One bounded binary message. Both IDs are nonzero and sequences are per direction.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Frame {
    pub job: u64,
    pub sequence: u64,
    pub message: Message,
    pub payload: Vec<u8>,
}

impl Frame {
    /// Reads one frame. A clean EOF before its prefix returns `None`.
    ///
    /// # Errors
    /// Reports I/O failures, truncation and invalid headers or lengths.
    pub fn read(input: &mut impl Read) -> io::Result<Option<Self>> {
        let mut length = [0; 4];
        loop {
            match input.read(&mut length[..1]) {
                Ok(0) => return Ok(None),
                Ok(_) => break,
                Err(error) if error.kind() == ErrorKind::Interrupted => continue,
                Err(error) => return Err(error),
            }
        }
        input.read_exact(&mut length[1..])?;
        let length = u32::from_be_bytes(length) as usize;
        if !(HEADER..=HEADER + MAX_PAYLOAD).contains(&length) {
            return Err(invalid("invalid worker frame length"));
        }
        let mut header = [0; HEADER];
        input.read_exact(&mut header)?;
        let [version, tag, job @ ..] = header;
        if version != VERSION {
            return Err(invalid("unsupported worker protocol version"));
        }
        let (job, sequence) = job.split_at(8);
        let mut frame = Self {
            job: u64::from_be_bytes(job.try_into().map_err(io::Error::other)?),
            sequence: u64::from_be_bytes(sequence.try_into().map_err(io::Error::other)?),
            message: Message::try_from(tag)?,
            payload: vec![0; length - HEADER],
        };
        input.read_exact(&mut frame.payload)?;
        frame.validate()?;
        Ok(Some(frame))
    }

    /// Writes a complete frame in network byte order.
    ///
    /// # Errors
    /// Rejects invalid frames before writing and reports any write failure.
    pub fn write(&self, output: &mut impl Write) -> io::Result<()> {
        self.validate()?;
        let length = u32::try_from(HEADER + self.payload.len()).map_err(io::Error::other)?;
        let mut bytes = Vec::with_capacity(4 + length as usize);
        bytes.extend_from_slice(&length.to_be_bytes());
        bytes.extend_from_slice(&[VERSION, self.message as u8]);
        bytes.extend_from_slice(&self.job.to_be_bytes());
        bytes.extend_from_slice(&self.sequence.to_be_bytes());
        bytes.extend_from_slice(&self.payload);
        output.write_all(&bytes)
    }

    pub(super) fn validate(&self) -> io::Result<()> {
        if self.job == 0 || self.sequence == 0 || self.payload.len() > MAX_PAYLOAD {
            return Err(invalid("invalid worker frame"));
        }
        match (self.message, self.payload.as_slice()) {
            (Message::Start, [kind, ..]) => Kind::try_from(*kind).map(|_| ()),
            (Message::Start, []) => Err(invalid("missing worker kind")),
            (Message::Hello | Message::Cancel, [_, ..]) => Err(invalid("unexpected payload")),
            (Message::Answer, bytes) if bytes.len() < 8 => {
                Err(invalid("missing question sequence"))
            }
            _ => Ok(()),
        }
    }
}

pub(super) fn invalid(reason: &'static str) -> io::Error {
    io::Error::new(ErrorKind::InvalidData, reason)
}
