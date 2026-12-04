use std::io::{self, ErrorKind};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

use core_rules::dictation::{MAX_SAMPLES, SAMPLE_RATE};
use core_rules::worker::MAX_PAYLOAD;

use crate::worker::serve::Control;

pub(super) const PCM: &[u8] = b"pcm";
pub(super) const TEXT: u8 = 0xff;
pub(super) const MAX_TRANSCRIPT: usize = 1024 * 1024;
pub(super) const PCM_PER_FRAME: usize = (MAX_PAYLOAD - 8) / size_of::<f32>();
const MIN_SAMPLES: usize = SAMPLE_RATE / 10;
const MAX_STREAM: usize = SAMPLE_RATE * 60 * 60;

pub(crate) fn run(start: &[u8], control: &Control) -> io::Result<Vec<u8>> {
    let [client, p0, p1, p2, p3, _generation @ ..] = start else {
        return Err(invalid("missing speech grant"));
    };
    let stream = match client {
        1 => false,
        2 | 3 => true,
        _ => return Err(invalid("unknown speech client")),
    };
    if u32::from_be_bytes([*p0, *p1, *p2, *p3]) != std::process::id() || start.len() <= 13 {
        return Err(invalid(
            "speech grant belongs to another worker or lacks a model path",
        ));
    }
    let root = Path::new(std::ffi::OsStr::from_bytes(&start[13..]));
    if !root.is_absolute() {
        return Err(invalid("expected an absolute speech model path"));
    }

    let mut model = Model::new(root);
    let mut received = 0;
    let mut decoded = 0;
    let mut audio = Vec::new();
    let mut transcript = String::new();
    loop {
        let block = control.ask(PCM.to_vec())?;
        let (samples, tail) = block.as_chunks::<4>();
        if !tail.is_empty() || samples.len() > PCM_PER_FRAME {
            return Err(invalid("invalid PCM frame"));
        }
        received += samples.len();
        if received > if stream { MAX_STREAM } else { MAX_SAMPLES } {
            return Err(invalid("speech audio exceeds the sample limit"));
        }
        for bytes in samples {
            let sample = f32::from_le_bytes(*bytes);
            if !sample.is_finite() {
                return Err(invalid("invalid PCM sample"));
            }
            audio.push(sample);
            if audio.len() == MAX_SAMPLES {
                append(&mut model, &mut transcript, &audio, control)?;
                decoded += audio.len();
                control.progress(
                    u32::try_from(decoded)
                        .map_err(io::Error::other)?
                        .to_be_bytes()
                        .to_vec(),
                );
                audio.clear();
            }
        }
        if block.is_empty() {
            break;
        }
    }
    if stream && received == 0 {
        return Err(invalid("empty speech audio"));
    }
    append(&mut model, &mut transcript, &audio, control)?;
    if transcript.len() <= MAX_PAYLOAD {
        return Ok(transcript.into_bytes());
    }
    for part in transcript.as_bytes().chunks(MAX_PAYLOAD - 1) {
        let payload = [&[TEXT], part].concat();
        if !control.ask(payload)?.is_empty() {
            return Err(invalid("unexpected speech transcript acknowledgement"));
        }
    }
    Ok(Vec::new())
}

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(ErrorKind::InvalidData, message)
}

fn append(
    model: &mut Model<'_>,
    text: &mut String,
    pcm: &[f32],
    control: &Control,
) -> io::Result<()> {
    if pcm.len() < MIN_SAMPLES {
        return Ok(());
    }
    let chunk = model.recognize(pcm, control)?;
    if !chunk.is_empty() {
        if text.len() + chunk.len() + usize::from(!text.is_empty()) > MAX_TRANSCRIPT {
            return Err(invalid("transcript exceeds the speech reply limit"));
        }
        if !text.is_empty() {
            text.push(' ');
        }
        text.push_str(&chunk);
    }
    Ok(())
}

struct Model<'a> {
    root: &'a Path,
    #[cfg(target_os = "macos")]
    recognizer: Option<islandcast_mac::downloads_extras::parakeet::WorkerModel>,
}

impl<'a> Model<'a> {
    fn new(root: &'a Path) -> Self {
        Self {
            root,
            #[cfg(target_os = "macos")]
            recognizer: None,
        }
    }

    fn recognize(&mut self, pcm: &[f32], control: &Control) -> io::Result<String> {
        #[cfg(test)]
        if super::tests::is_fixture() {
            return super::tests::fake_model(self.root, pcm);
        }
        #[cfg(target_os = "macos")]
        {
            use islandcast_mac::downloads_extras::parakeet::WorkerModel;
            let cancellation = control.speech_cancellation();
            if self.recognizer.is_none() {
                self.recognizer = Some(WorkerModel::open(self.root).map_err(io::Error::other)?);
            }
            self.recognizer
                .as_ref()
                .ok_or_else(|| io::Error::other("speech model failed to load"))?
                .recognize(pcm, cancellation)
                .map_err(io::Error::other)
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = (self.root, pcm, control);
            Err(io::Error::new(
                ErrorKind::Unsupported,
                "Core ML requires macOS",
            ))
        }
    }
}
