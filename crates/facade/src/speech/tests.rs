use std::io::{self, Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use core_rules::dictation::{Destination, Session};
use core_rules::downloads_extras::Cancellation;
use core_rules::speech::{Busy, PasteTarget};
use rustix::process::{Pid, Signal, kill_process};

use super::host::{DownloadError, Host};

const DEADLINE: Duration = Duration::from_secs(8);
static SAMPLES: [f32; 32_000] = [0.25; 32_000];

pub(super) fn is_fixture() -> bool {
    std::env::var_os("ISLANDCAST_TEST_SPEECH_WORKER").is_some()
}

pub(super) fn fake_model(path: &Path, samples: &[f32]) -> io::Result<String> {
    let mut model = UnixStream::connect(path)?;
    model.set_read_timeout(Some(DEADLINE * 2))?;
    model.write_all(&std::process::id().to_be_bytes())?;
    model.write_all(&(samples.len() as u32).to_be_bytes())?;
    let mut text = String::new();
    model.read_to_string(&mut text)?;
    Ok(text)
}

pub(super) fn worker_command() -> io::Result<Command> {
    let mut command = Command::new(std::env::current_exe()?);
    command
        .args(["--exact", "speech::tests::worker_entry", "--ignored"])
        .env("ISLANDCAST_TEST_SPEECH_WORKER", "1");
    Ok(command)
}

#[test]
#[ignore = "launched with an inherited worker socket"]
fn worker_entry() {
    let mut tools = 0;
    // SAFETY: The spawning host installed the socket on descriptor 3.
    let status = unsafe { crate::worker::ic_worker_run(3, &mut tools) };
    assert_eq!(status, crate::OK);
}

#[test]
#[ignore = "launched as the disposable host in app_death_ends_inference"]
fn app_entry() {
    let path = PathBuf::from(std::env::var_os("ISLANDCAST_TEST_SPEECH_SOCKET").unwrap());
    let host = Host::new(path, worker_command);
    let generation = host.prepare_download().unwrap();
    host.download(generation, &SAMPLES).unwrap();
}

struct Fixture {
    _folder: tempfile::TempDir,
    listener: UnixListener,
    path: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        // Keep the address under the platform's Unix socket path limit.
        let folder = tempfile::tempdir_in("/tmp").unwrap();
        let path = folder.path().join("model");
        let listener = UnixListener::bind(&path).unwrap();
        Self {
            _folder: folder,
            listener,
            path,
        }
    }

    fn host(&self) -> Host {
        Host::new(self.path.clone(), worker_command)
    }

    fn decoding(&self) -> (Pid, UnixStream) {
        use rustix::event::{PollFd, PollFlags, Timespec, poll};

        let timeout = Timespec {
            tv_sec: DEADLINE.as_secs() as _,
            tv_nsec: 0,
        };
        let mut fds = [PollFd::new(&self.listener, PollFlags::IN)];
        assert_eq!(poll(&mut fds, Some(&timeout)).unwrap(), 1);
        let (mut model, _) = self.listener.accept().unwrap();
        model.set_read_timeout(Some(DEADLINE)).unwrap();
        let mut info = [0; 8];
        model.read_exact(&mut info).unwrap();
        let [pid, count] = info.as_chunks::<4>().0 else {
            unreachable!()
        };
        assert_eq!(u32::from_be_bytes(*count), SAMPLES.len() as u32);
        (Pid::from_raw(i32::from_be_bytes(*pid)).unwrap(), model)
    }
}

fn reply(mut model: UnixStream, text: &str) {
    model.write_all(text.as_bytes()).unwrap();
    model.shutdown(std::net::Shutdown::Write).unwrap();
}

#[test]
fn dictation_preempts_a_download_and_discards_late_text() {
    let fixture = Fixture::new();
    let host = fixture.host();
    let prepared = host.prepare_download().unwrap();
    let mut session = Session::default();
    thread::scope(|scope| {
        let old_job = scope.spawn(|| host.download(prepared, &SAMPLES));
        let (_, old_model) = fixture.decoding();
        let token = session.start().unwrap();
        host.reserve_dictation(token).unwrap();
        assert_eq!(host.prepare_download(), Err(Busy));
        assert!(matches!(
            host.download(prepared, &SAMPLES),
            Err(DownloadError::Busy)
        ));
        assert!(matches!(
            host.http::<DownloadError>(&Cancellation::default(), |_, _| unreachable!()),
            Err(DownloadError::Busy)
        ));
        session.finish();
        let (send, receive) = mpsc::channel();
        let speech = &host;
        scope.spawn(move || send.send(speech.dictation(token, &SAMPLES)).unwrap());
        reply(old_model, "stale text");
        assert!(old_job.join().unwrap().unwrap().is_none());
        let (_, new_model) = fixture.decoding();
        reply(new_model, "new text");
        let result = receive.recv_timeout(DEADLINE).unwrap().unwrap().unwrap();
        assert_eq!(result.text, "new text");
        assert_eq!(
            host.delivery(
                &result,
                &session,
                Destination::PasteAndCopy,
                PasteTarget::Changed
            ),
            Some(Destination::Copy)
        );
        host.cancel_dictation(token);
        assert_eq!(
            host.delivery(&result, &session, Destination::Copy, PasteTarget::Matches),
            None
        );
    });
}

#[test]
fn cancelling_http_reaps_a_stuck_worker_and_releases_speech() {
    let fixture = Fixture::new();
    let host = fixture.host();
    let cancel = Cancellation::default();
    thread::scope(|scope| {
        let job = scope.spawn(|| {
            let mut input = &SAMPLES[..];
            host.http::<DownloadError>(&cancel, |frame, _| {
                let (samples, rest) = input.split_at(input.len().min(frame.len()));
                frame[..samples.len()].copy_from_slice(samples);
                input = rest;
                Ok(samples.len())
            })
        });
        let (pid, mut model) = fixture.decoding();
        assert_eq!(host.prepare_download(), Err(Busy));
        cancel.cancel();
        host.cancel_http(&cancel);
        assert_eq!(model.read(&mut [0]).unwrap(), 0);
        assert!(matches!(job.join().unwrap(), Ok(None)));
        assert_eq!(
            kill_process(pid, Signal::CONT),
            Err(rustix::io::Errno::SRCH)
        );
        assert!(host.prepare_download().is_ok());
    });
}

#[test]
fn worker_death_releases_the_lease_after_reap() {
    let fixture = Fixture::new();
    let host = fixture.host();
    let prepared = host.prepare_download().unwrap();
    thread::scope(|scope| {
        let job = scope.spawn(|| host.download(prepared, &SAMPLES));
        let (pid, _model) = fixture.decoding();
        kill_process(pid, Signal::KILL).unwrap();
        let error = job.join().unwrap().err().unwrap();
        assert!(
            matches!(error, DownloadError::Worker(error) if error.kind() == io::ErrorKind::Other)
        );
        assert_eq!(
            kill_process(pid, Signal::CONT),
            Err(rustix::io::Errno::SRCH)
        );
        assert!(host.prepare_download().is_ok());
    });
}

#[test]
fn app_death_ends_inference_in_the_worker() {
    let fixture = Fixture::new();
    let mut app = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "speech::tests::app_entry", "--ignored"])
        .env("ISLANDCAST_TEST_SPEECH_SOCKET", &fixture.path)
        .spawn()
        .unwrap();
    let (_, mut model) = fixture.decoding();
    app.kill().unwrap();
    assert!(!app.wait().unwrap().success());
    assert_eq!(model.read(&mut [0]).unwrap(), 0);
}

#[test]
fn http_keeps_a_bounded_fifo_after_dictation_preempts() {
    fn request(
        host: &Host,
        cancel: &Cancellation,
    ) -> Result<Option<super::host::ResultText>, DownloadError> {
        let mut input = &SAMPLES[..];
        host.http(cancel, |frame, _| {
            let (samples, rest) = input.split_at(input.len().min(frame.len()));
            frame[..samples.len()].copy_from_slice(samples);
            input = rest;
            Ok(samples.len())
        })
    }

    let fixture = Fixture::new();
    let host = fixture.host();
    let pending: [Cancellation; core_rules::transcription_server::MAX_CLIENTS] =
        std::array::from_fn(|_| Cancellation::default());
    thread::scope(|scope| {
        let active = scope.spawn(|| request(&host, &Cancellation::default()));
        let (_, model) = fixture.decoding();
        let http = &host;
        let requests: Vec<_> = pending
            .iter()
            .enumerate()
            .map(|(index, cancel)| {
                let request = scope.spawn(move || request(http, cancel));
                host.wait_for_http(index + 2);
                request
            })
            .collect();
        assert!(matches!(
            request(&host, &Cancellation::default()),
            Err(DownloadError::Busy)
        ));

        let mut session = Session::default();
        let token = session.start().unwrap();
        host.reserve_dictation(token).unwrap();
        for cancel in &pending[2..] {
            cancel.cancel();
            host.cancel_http(cancel);
        }
        reply(model, "preempted");
        assert!(active.join().unwrap().unwrap().is_none());
        let dictation = scope.spawn(move || http.dictation(token, &SAMPLES));
        let (_, model) = fixture.decoding();
        reply(model, "dictation");
        assert_eq!(
            dictation.join().unwrap().unwrap().unwrap().text,
            "dictation"
        );

        let long = "ł".repeat(core_rules::worker::MAX_PAYLOAD / 2 + 1);
        for (index, request) in requests.into_iter().enumerate() {
            if index < 2 {
                let (_, model) = fixture.decoding();
                let text = if index == 0 { "first request" } else { &long };
                reply(model, text);
                assert_eq!(request.join().unwrap().unwrap().unwrap().text, text);
            } else {
                assert!(request.join().unwrap().unwrap().is_none());
            }
        }
        assert!(host.prepare_download().is_ok());
    });
}

#[test]
fn a_reaped_workers_done_cannot_cross_the_next_dictation_generation() {
    let fixture = Fixture::new();
    let host = fixture.host();
    let prepared = host.prepare_download().unwrap();
    let mut session = Session::default();
    thread::scope(|scope| {
        let job = scope.spawn(|| host.download(prepared, &SAMPLES));
        let (_, model) = fixture.decoding();
        let token = session.start().unwrap();
        host.reserve_after_ack(token, || reply(model, "already acknowledged"));
        assert!(job.join().unwrap().unwrap().is_none());
        host.cancel_dictation(token);
        assert!(host.prepare_download().is_ok());
    });
}
