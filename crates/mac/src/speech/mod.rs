use std::collections::BTreeMap;
use std::ffi::{CString, OsStr};
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::net::UnixStream;
use std::process::Command;
use std::ptr;

const WORKER_FD: i32 = 3;

/// Starts one speech worker with only its private socket and redirected standard streams.
///
/// # Errors
/// Returns an error if the child arguments are invalid or macOS refuses to spawn it.
pub fn spawn_worker(command: &Command, socket: &UnixStream) -> io::Result<i32> {
    let executable = CString::new(command.get_program().as_bytes())?;
    let args: Vec<_> = std::iter::once(command.get_program())
        .chain(command.get_args())
        .map(|arg| CString::new(arg.as_bytes()))
        .collect::<Result<_, _>>()?;
    let mut env: BTreeMap<_, _> = std::env::vars_os().collect();
    for (name, value) in command.get_envs() {
        if let Some(value) = value {
            env.insert(name.to_owned(), value.to_owned());
        } else {
            env.remove(name);
        }
    }
    let env: Vec<_> = env
        .into_iter()
        .map(|(mut name, value)| {
            name.push(OsStr::new("="));
            name.push(value);
            CString::new(name.as_bytes())
        })
        .collect::<Result<_, _>>()?;
    let pointers = |strings: &[CString]| {
        strings
            .iter()
            .map(|string| string.as_ptr().cast_mut())
            .chain(std::iter::once(ptr::null_mut()))
            .collect::<Vec<_>>()
    };
    let args = pointers(&args);
    let env = pointers(&env);
    // SAFETY: The socket is live. A successful duplication returns a new descriptor.
    let inherited =
        unsafe { libc::fcntl(socket.as_raw_fd(), libc::F_DUPFD_CLOEXEC, WORKER_FD + 1) };
    if inherited < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: The descriptor returned above is freshly owned.
    let inherited = unsafe { OwnedFd::from_raw_fd(inherited) };
    let mut actions = Actions::new()?;
    // SAFETY: File actions are initialized and the socket remains live until spawn returns.
    unsafe {
        for fd in 0..=2 {
            check(libc::posix_spawn_file_actions_addopen(
                &mut actions.0,
                fd,
                c"/dev/null".as_ptr(),
                libc::O_RDWR,
                0,
            ))?;
        }
        check(libc::posix_spawn_file_actions_adddup2(
            &mut actions.0,
            inherited.as_raw_fd(),
            WORKER_FD,
        ))?;
    }

    let mut attributes = Attributes::new()?;
    let mut pid = 0;
    // SAFETY: Spawn consumes initialized attributes and actions, and the valid, terminated
    // arguments and environment arrays stay live for the call.
    unsafe {
        check(libc::posix_spawnattr_setpgroup(&mut attributes.0, 0))?;
        let flags = libc::POSIX_SPAWN_CLOEXEC_DEFAULT | libc::POSIX_SPAWN_SETPGROUP;
        check(libc::posix_spawnattr_setflags(
            &mut attributes.0,
            flags as i16,
        ))?;
        check(libc::posix_spawn(
            &mut pid,
            executable.as_ptr(),
            &actions.0,
            &attributes.0,
            args.as_ptr(),
            env.as_ptr(),
        ))?;
    }
    Ok(pid)
}

struct Actions(libc::posix_spawn_file_actions_t);

impl Actions {
    fn new() -> io::Result<Self> {
        let mut actions = ptr::null_mut();
        // SAFETY: The pointer slot is writable. Success initializes it.
        check(unsafe { libc::posix_spawn_file_actions_init(&mut actions) })?;
        Ok(Self(actions))
    }
}

impl Drop for Actions {
    fn drop(&mut self) {
        // SAFETY: This instance owns the initialized actions.
        unsafe { libc::posix_spawn_file_actions_destroy(&mut self.0) };
    }
}

struct Attributes(libc::posix_spawnattr_t);

impl Attributes {
    fn new() -> io::Result<Self> {
        let mut attributes = ptr::null_mut();
        // SAFETY: The pointer slot is writable. Success initializes it.
        check(unsafe { libc::posix_spawnattr_init(&mut attributes) })?;
        Ok(Self(attributes))
    }
}

impl Drop for Attributes {
    fn drop(&mut self) {
        // SAFETY: This instance owns the initialized attributes.
        unsafe { libc::posix_spawnattr_destroy(&mut self.0) };
    }
}

fn check(status: i32) -> io::Result<()> {
    if status == 0 {
        Ok(())
    } else {
        Err(io::Error::from_raw_os_error(status))
    }
}
