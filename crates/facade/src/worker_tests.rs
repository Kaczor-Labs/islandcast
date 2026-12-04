use std::io::{self, ErrorKind, Write};
use std::os::fd::AsRawFd;
use std::os::unix::net::UnixStream;
use std::sync::{
    Mutex, MutexGuard, PoisonError,
    mpsc::{self, Receiver},
};
use std::time::{Duration, Instant};
use std::{path::Path, ptr, slice, thread};

use core_rules::worker::{Frame, Kind, Message};

use crate::worker::{
    CLOSED, DESTINATION_EXISTS, IcWorker, ic_worker_close, ic_worker_open, ic_worker_publish,
    ic_worker_read, ic_worker_run, ic_worker_send, serve, serve_with_writer, write_with_timeout,
};
use crate::{IcBuf, OK, ic_buf_free};

#[path = "worker_process_tests.rs"]
mod process;

fn open(socket: &UnixStream, kind: Kind, payload: &[u8]) -> *mut IcWorker {
    let mut worker = ptr::null_mut();
    // SAFETY: The socket and payload are live, and the output is writable.
    assert_eq!(
        unsafe {
            ic_worker_open(
                socket.as_raw_fd(),
                41,
                kind as u8,
                payload.as_ptr(),
                payload.len() as u32,
                &mut worker,
            )
        },
        OK
    );
    worker
}

fn next(worker: *mut IcWorker) -> (i32, u8, u64, Vec<u8>) {
    let (mut tag, mut sequence, mut buffer) = (0, 0, IcBuf::default());
    // SAFETY: The worker is live, outputs are disjoint, and the buffer is freed once here.
    unsafe {
        let status = ic_worker_read(worker, &mut tag, &mut sequence, &mut buffer);
        let bytes = if buffer.data.is_null() {
            vec![]
        } else {
            slice::from_raw_parts(buffer.data, buffer.len as usize).to_vec()
        };
        assert_eq!(ic_buf_free(buffer), OK);
        (status, tag, sequence, bytes)
    }
}

// Process creation can copy descriptors before close-on-exec takes effect (fork/exec on
// Linux, posix_spawn on Darwin). Rust also sets close-on-exec after socketpair on Darwin.
// Serialize test socket creation, closes that must produce EOF or a broken pipe, and spawns.
static SPAWN: Mutex<()> = Mutex::new(());

pub(crate) fn lock_spawn() -> MutexGuard<'static, ()> {
    SPAWN.lock().unwrap_or_else(PoisonError::into_inner)
}

pub(crate) fn sockets() -> (UnixStream, UnixStream) {
    let _spawn = lock_spawn();
    let (host, worker) = UnixStream::pair().unwrap();
    host.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
    (host, worker)
}

pub(crate) fn close_socket(socket: UnixStream) {
    let _spawn = lock_spawn();
    drop(socket);
}

fn run_worker<T: Send + 'static>(worker: impl FnOnce() -> T + Send + 'static) -> Receiver<T> {
    let (result, receive) = mpsc::channel();
    thread::spawn(move || {
        let _ = result.send(worker());
    });
    receive
}

#[test]
fn abi_worker_routes_a_job_and_emits_only_one_terminal_frame() {
    let (host, worker) = sockets();
    let runner = run_worker(move || {
        // SAFETY: The inherited socket is live until this synchronous call ends.
        unsafe { ic_worker_run(worker.as_raw_fd(), &mut 0) }
    });
    let job = open(&host, Kind::Web, b"https://example.org/a?utm_source=x");
    assert_eq!(next(job), (OK, Message::Hello as u8, 1, vec![]));
    assert_eq!(
        next(job),
        (
            OK,
            Message::Done as u8,
            2,
            b"https://example.org/a".to_vec()
        )
    );
    assert_eq!(next(job).0, CLOSED);
    // SAFETY: The job has no overlapping calls and is closed exactly once.
    assert_eq!(unsafe { ic_worker_close(job) }, OK);
    assert_eq!(
        runner
            .recv_timeout(Duration::from_secs(5))
            .expect("worker did not finish"),
        OK
    );
}

#[test]
fn abi_question_answer_and_cancel_use_the_same_running_job() {
    let (host, worker) = sockets();
    let runner = run_worker(move || {
        serve(&worker, |_, _, control| {
            assert_eq!(control.ask(b"next".to_vec())?, b"block");
            assert!(control.ask(b"finish".to_vec()).is_err());
            assert!(control.cancelled());
            #[cfg(target_os = "macos")]
            assert!(control.speech_cancellation().is_cancelled());
            control.progress(b"late progress".to_vec());
            Err(io::Error::other("cancelled"))
        })
    });
    let job = open(&host, Kind::Speech, b"");
    assert_eq!(next(job), (OK, Message::Hello as u8, 1, vec![]));
    assert_eq!(
        next(job),
        (OK, Message::Question as u8, 2, b"next".to_vec())
    );
    // SAFETY: The job is live and the payload points at five readable bytes.
    assert_eq!(
        unsafe { ic_worker_send(job, Message::Answer as u8, 2, b"block".as_ptr(), 5) },
        OK
    );
    assert_eq!(
        next(job),
        (OK, Message::Question as u8, 3, b"finish".to_vec())
    );
    // SAFETY: The job is live, and Cancel's payload is empty.
    assert_eq!(
        unsafe { ic_worker_send(job, Message::Cancel as u8, 0, ptr::null(), 0) },
        OK
    );
    assert_eq!(
        next(job),
        (OK, Message::Error as u8, 4, b"cancelled".to_vec())
    );
    // SAFETY: The job has no overlapping calls and is closed exactly once.
    assert_eq!(unsafe { ic_worker_close(job) }, OK);
    runner
        .recv_timeout(Duration::from_secs(5))
        .expect("worker did not finish")
        .unwrap();
}

#[test]
fn host_death_unblocks_a_worker_waiting_for_an_answer() {
    let (host, worker) = sockets();
    let runner = run_worker(move || {
        serve(&worker, |_, _, control| {
            assert!(control.ask(b"next".to_vec()).is_err());
            assert!(control.cancelled());
            Err(io::Error::other("cancelled"))
        })
    });
    let job = open(&host, Kind::Index, b"");
    assert_eq!(next(job).1, Message::Hello as u8);
    assert_eq!(next(job).1, Message::Question as u8);
    // SAFETY: The job has no overlapping calls and is closed exactly once.
    assert_eq!(unsafe { ic_worker_close(job) }, OK);
    close_socket(host);
    assert!(
        runner
            .recv_timeout(Duration::from_secs(5))
            .expect("worker did not finish")
            .is_err()
    );
}

#[test]
fn a_stalled_writer_cancels_the_job() {
    let (mut host, worker) = sockets();
    let start = Frame {
        job: 41,
        sequence: 1,
        message: Message::Start,
        payload: vec![Kind::Media as u8],
    };
    start.write(&mut host).unwrap();
    let runner = run_worker(move || {
        serve_with_writer(
            &worker,
            |mut socket, frame| {
                if frame.message == Message::Progress {
                    let filler = [0; 8192];
                    loop {
                        match socket.write(&filler) {
                            Ok(0) => panic!("worker socket closed before the stall"),
                            Ok(_) => {}
                            Err(error) if error.kind() == ErrorKind::WouldBlock => break,
                            Err(error) => return Err(error),
                        }
                    }
                    return write_with_timeout(socket, frame, Duration::ZERO);
                }
                frame.write(&mut socket)
            },
            |_, _, control| {
                control.progress(vec![0]);
                control.wait_until_cancelled();
                Err(io::Error::other("cancelled"))
            },
        )
    });
    let error = runner
        .recv_timeout(Duration::from_secs(5))
        .expect("worker did not finish")
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::TimedOut);
}

#[test]
fn failed_cancel_write_does_not_turn_premature_eof_into_a_clean_end() {
    let (host, peer) = sockets();
    let job = open(&host, Kind::Web, b"");
    close_socket(peer);
    let started = Instant::now();
    // SAFETY: The job is live, and Cancel's payload is empty.
    let send = unsafe { ic_worker_send(job, Message::Cancel as u8, 0, ptr::null(), 0) };
    let elapsed = started.elapsed();
    let first_read = next(job).0;
    let second_read = next(job).0;
    // SAFETY: The job is closed exactly once and has no overlapping calls.
    assert_eq!(unsafe { ic_worker_close(job) }, OK);
    assert_eq!(send, crate::INTERNAL, "Cancel write took {elapsed:?}");
    assert!(
        elapsed < Duration::from_secs(1),
        "Cancel write took {elapsed:?}"
    );
    assert_eq!(first_read, crate::INVALID_ENVELOPE);
    assert_eq!(second_read, crate::INVALID_ENVELOPE);
}

#[test]
fn abi_publication_never_replaces_an_existing_destination() {
    let folder = tempfile::tempdir().unwrap();
    let destination = folder.path().join("output");
    let publish = |path: &Path, bytes: &[u8]| {
        let path = path.as_os_str().as_encoded_bytes();
        // SAFETY: Both borrowed slices remain live for the call.
        unsafe {
            ic_worker_publish(
                path.as_ptr(),
                path.len() as u32,
                bytes.as_ptr(),
                bytes.len() as u32,
            )
        }
    };
    assert_eq!(publish(&destination, b"first"), OK);
    assert_eq!(publish(&destination, b"second"), DESTINATION_EXISTS);
    assert_eq!(std::fs::read(destination).unwrap(), b"first");
}

#[test]
fn closing_the_host_kills_and_reaps_a_running_tool() {
    use std::fs;

    use rustix::io::Errno;
    use rustix::process::{Pid, WaitOptions, waitpid};

    let folder = tempfile::tempdir().unwrap();
    let marker = folder.path().join("tool-pid");
    let payload = serde_json::json!({
        "executable": "/bin/sh",
        "arguments": ["-c", "echo $$ > \"$1\"; exec /bin/sleep 600", "sh", marker]
    })
    .to_string()
    .replace('/', "\\/");
    let (host, worker) = sockets();
    let runner = run_worker(move || {
        let mut group = 0;
        // SAFETY: The inherited socket and output stay live for the call.
        let status = unsafe { ic_worker_run(worker.as_raw_fd(), &mut group) };
        assert_eq!(group, 1);
        assert_ne!(status, OK);
    });
    let spawn = lock_spawn();
    let job = open(&host, Kind::Tools, payload.as_bytes());
    assert_eq!(next(job).1, Message::Hello as u8);
    let deadline = Instant::now() + Duration::from_secs(3);
    let pid = loop {
        if let Some(pid) = fs::read_to_string(&marker)
            .ok()
            .and_then(|bytes| bytes.trim().parse().ok())
            .and_then(Pid::from_raw)
        {
            break Some(pid);
        }
        if Instant::now() >= deadline {
            break None;
        }
        thread::sleep(Duration::from_millis(5));
    };
    drop(spawn);
    // SAFETY: The job has no overlapping calls and is closed exactly once.
    assert_eq!(unsafe { ic_worker_close(job) }, OK);
    close_socket(host);
    runner
        .recv_timeout(Duration::from_secs(5))
        .expect("worker did not finish");
    let pid = pid.expect("worker did not launch its tool");
    assert_eq!(
        waitpid(Some(pid), WaitOptions::NOHANG).unwrap_err(),
        Errno::CHILD
    );
}

#[test]
fn abi_extended_worker_invokes_the_movie_codec_and_publishes_only_after_answer() {
    use crate::worker::ic_worker_run_media;
    use std::ffi::{CStr, c_char};
    use std::os::unix::ffi::OsStrExt;

    extern "C" fn codec(source: *const c_char, output: *const c_char, _: f64, _: f64) -> i32 {
        // SAFETY: Both paths come from the synchronous codec entry point and stay live.
        let (source, output) = unsafe { (CStr::from_ptr(source), CStr::from_ptr(output)) };
        let path = |bytes| Path::new(std::ffi::OsStr::from_bytes(bytes));
        i32::from(std::fs::copy(path(source.to_bytes()), path(output.to_bytes())).is_err())
    }

    let folder = tempfile::tempdir().unwrap();
    let source = folder.path().join("Input.mov");
    let destination = folder.path().join("Output.mp4");
    std::fs::write(&source, b"recording").unwrap();
    let request =
        serde_json::json!({"op":"movie","source":source,"destination":destination,"recover":false});
    let input = [b"media:1\n".as_slice(), request.to_string().as_bytes()].concat();
    let (host, worker) = sockets();
    let runner = run_worker(move || {
        // SAFETY: The worker socket, out flag and codec stay live until the call returns.
        unsafe { ic_worker_run_media(worker.as_raw_fd(), &mut 0, Some(codec)) }
    });
    let job = open(&host, Kind::Media, &input);
    assert_eq!(next(job).1, Message::Hello as u8);
    let (status, tag, sequence, data) = next(job);
    assert_eq!(
        (status, tag, data.as_slice()),
        (OK, Message::Question as u8, b"publish".as_slice())
    );
    assert!(!destination.exists());
    // SAFETY: The worker is live and the payload stays borrowed for this call.
    assert_eq!(
        unsafe { ic_worker_send(job, Message::Answer as u8, sequence, b"publish".as_ptr(), 7) },
        OK
    );
    assert_eq!(next(job).1, Message::Done as u8);
    // SAFETY: All other calls have completed and the worker is closed exactly once.
    assert_eq!(unsafe { ic_worker_close(job) }, OK);
    assert_eq!(runner.recv_timeout(Duration::from_secs(5)).unwrap(), OK);
    assert_eq!(std::fs::read(destination).unwrap(), b"recording");
}

#[test]
fn explicit_replace_updates_the_confirmed_filename_and_exclusive_rejects_a_collision() {
    let folder = tempfile::tempdir().unwrap();
    let source = folder.path().join("Still.rgba");
    let destination = folder.path().join("Still.png");
    std::fs::write(&source, [255; 4]).unwrap();
    std::fs::write(&destination, b"existing").unwrap();

    for (publication, terminal) in [("exclusive", Message::Error), ("replace", Message::Done)] {
        let request = serde_json::json!({"op":"still","source":source,"destination":destination,
            "width":1,"height":1,"scale":1.0,"publication":publication});
        let input = [b"media:1\n".as_slice(), request.to_string().as_bytes()].concat();
        let (host, worker) = sockets();
        let runner = run_worker(move || {
            // SAFETY: The worker socket and writable out flag stay live until the call returns.
            unsafe { ic_worker_run(worker.as_raw_fd(), &mut 0) }
        });
        let job = open(&host, Kind::Media, &input);
        assert_eq!(next(job).1, Message::Hello as u8);
        let (status, tag, sequence, _) = next(job);
        assert_eq!((status, tag), (OK, Message::Question as u8));
        assert_eq!(std::fs::read(&destination).unwrap(), b"existing");
        // SAFETY: The worker and borrowed payload are live during the call.
        assert_eq!(
            unsafe { ic_worker_send(job, Message::Answer as u8, sequence, b"publish".as_ptr(), 7) },
            OK
        );
        assert_eq!(next(job).1, terminal as u8);
        // SAFETY: All calls have returned and the worker is closed exactly once.
        assert_eq!(unsafe { ic_worker_close(job) }, OK);
        assert_eq!(runner.recv_timeout(Duration::from_secs(5)).unwrap(), OK);
        assert!(!folder.path().join("Still (1).png").exists());
    }
    assert!(
        std::fs::read(destination)
            .unwrap()
            .starts_with(b"\x89PNG\r\n\x1a\n")
    );
}

#[test]
fn speech_worker_refuses_to_start_without_a_grant() {
    let (host, worker) = sockets();
    let runner = thread::spawn(move || {
        let mut group = 0;
        // SAFETY: The socket and the writable flag live through this call.
        unsafe { ic_worker_run(worker.as_raw_fd(), &mut group) }
    });
    let job = open(&host, Kind::Speech, b"");
    assert_eq!(next(job).1, Message::Hello as u8);
    assert_eq!(next(job).1, Message::Error as u8);
    // SAFETY: This test exclusively owns the live handle.
    assert_eq!(unsafe { ic_worker_close(job) }, OK);
    assert_eq!(runner.join().unwrap(), OK);
}
