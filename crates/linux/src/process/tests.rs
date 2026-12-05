use super::{Finished, Job, Limits};
use crate::tests::readable_within;
use rustix::process::{Pid, PidfdFlags, pidfd_open};
use std::os::unix::process::ExitStatusExt;
use std::process::Command;
use std::time::{Duration, Instant};

const LIMITS: Limits = Limits {
    timeout: Duration::from_secs(30),
    max_output: 1024,
};

fn sh(script: &str) -> Command {
    let mut command = Command::new("/bin/sh");
    command.args(["-c", script]);
    command
}

fn finish(mut job: Job) -> Finished {
    loop {
        assert!(readable_within(&job, 5_000), "job never became ready");
        if let Some(done) = job.drain().unwrap() {
            return done;
        }
    }
}

/// True once `pid` has exited, or is already gone.
fn ends(pid: i32) -> bool {
    match pidfd_open(Pid::from_raw(pid).unwrap(), PidfdFlags::empty()) {
        Ok(fd) => readable_within(&fd, 5_000),
        Err(_) => true,
    }
}

fn first_line_pid(bytes: &[u8]) -> i32 {
    String::from_utf8_lossy(bytes)
        .lines()
        .next()
        .unwrap()
        .trim()
        .parse()
        .unwrap()
}

#[test]
fn captures_both_streams_and_the_exit_code() {
    let done = finish(Job::spawn(sh("printf out; printf err >&2; exit 3"), LIMITS).unwrap());
    assert_eq!(done.stdout, b"out");
    assert_eq!(done.stderr, b"err");
    assert_eq!(done.status.code(), Some(3));
    assert!(!done.truncated && !done.killed);
}

#[test]
fn keeps_the_first_bytes_and_drains_the_rest_so_the_child_never_stalls() {
    let job = Job::spawn(sh("head -c 1000000 /dev/zero; printf end >&2"), LIMITS).unwrap();
    let done = finish(job);
    assert_eq!(done.stdout.len(), 1024);
    assert_eq!(done.stderr, b"end");
    assert!(done.truncated && done.status.success());
}

#[test]
fn the_leaders_exit_ends_the_job_and_its_group_even_with_pipes_held_open() {
    let started = Instant::now();
    let done = finish(Job::spawn(sh("sleep 30 & echo $!; printf done"), LIMITS).unwrap());
    assert!(started.elapsed() < Duration::from_secs(10));
    assert!(done.status.success());
    assert!(String::from_utf8_lossy(&done.stdout).ends_with("done"));
    assert!(ends(first_line_pid(&done.stdout)));
}

#[test]
fn kill_ends_a_running_group_and_the_deadline_follows_the_timeout() {
    let before = Instant::now();
    let mut job = Job::spawn(sh("sleep 30 & echo $!; wait"), LIMITS).unwrap();
    assert!(job.deadline() >= before + LIMITS.timeout);
    assert!(job.deadline() <= Instant::now() + LIMITS.timeout);
    while !job.stdout().contains(&b'\n') {
        assert!(readable_within(&job, 5_000));
        assert!(job.drain().unwrap().is_none());
    }
    let grandchild = first_line_pid(job.stdout());
    let done = job.kill().unwrap();
    assert!(done.killed);
    assert_eq!(done.status.signal(), Some(9));
    assert!(ends(grandchild));
}

#[test]
fn dropping_a_job_ends_its_group() {
    let mut job = Job::spawn(sh("sleep 30 & echo $!; wait"), LIMITS).unwrap();
    while !job.stdout().contains(&b'\n') {
        assert!(readable_within(&job, 5_000));
        job.drain().unwrap();
    }
    let grandchild = first_line_pid(job.stdout());
    drop(job);
    assert!(ends(grandchild));
}
