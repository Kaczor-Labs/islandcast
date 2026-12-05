use std::io::{self, ErrorKind};

use islandcast_linux::hyprland::{Event as HyprEvent, Events as HyprEvents};

/// Drains all ready Hyprland events. On `InvalidData` (an overlong line), immediately re-drains
/// so any events already parsed into `Events::ready` are delivered without waiting for new data.
pub fn drain_hyprland_events(events: &mut HyprEvents) -> io::Result<Vec<HyprEvent>> {
    let mut out = Vec::new();
    loop {
        match events.drain() {
            Ok(batch) => {
                out.extend(batch);
                return Ok(out);
            }
            Err(error) if error.kind() == ErrorKind::InvalidData => continue,
            Err(error) => return Err(error),
        }
    }
}

#[cfg(all(target_os = "linux", feature = "gtk"))]
pub mod glib_sources {
    use std::cell::RefCell;
    use std::collections::HashMap;
    use std::ffi::{c_int, c_uint, c_void};
    use std::os::fd::{AsRawFd, RawFd};
    use std::rc::Rc;
    use std::time::{Duration, Instant};

    use glib::translate::{FromGlib, IntoGlib};
    use glib::{ControlFlow, IOCondition, MainContext, SourceId};
    use islandcast_linux::hyprland::{Event as HyprEvent, Events as HyprEvents};
    use islandcast_linux::ipc::{Interest, Request, Server};

    use super::drain_hyprland_events;

    unsafe extern "C" {
        fn g_unix_fd_add_full(
            priority: c_int,
            fd: c_int,
            condition: c_uint,
            function: unsafe extern "C" fn(c_int, c_uint, *mut c_void) -> c_int,
            user_data: *mut c_void,
            notify: unsafe extern "C" fn(*mut c_void),
        ) -> c_uint;
        fn g_unix_signal_add_full(
            priority: c_int,
            signum: c_int,
            handler: unsafe extern "C" fn(*mut c_void) -> c_int,
            user_data: *mut c_void,
            notify: unsafe extern "C" fn(*mut c_void),
        ) -> c_uint;
    }

    pub fn unix_fd_add_local<F: FnMut(RawFd, IOCondition) -> ControlFlow + 'static>(
        fd: RawFd,
        condition: IOCondition,
        func: F,
    ) -> SourceId {
        unsafe extern "C" fn trampoline<F: FnMut(RawFd, IOCondition) -> ControlFlow + 'static>(
            fd: c_int,
            cond: c_uint,
            data: *mut c_void,
        ) -> c_int {
            let func = unsafe { &*(data as *const RefCell<F>) };
            let cond = unsafe { IOCondition::from_glib(cond) };
            (func.borrow_mut())(fd, cond).into_glib()
        }
        unsafe extern "C" fn destroy<F>(data: *mut c_void) {
            unsafe {
                let _ = Box::<RefCell<F>>::from_raw(data as *mut RefCell<F>);
            }
        }
        let context = MainContext::default();
        let _guard = context
            .acquire()
            .expect("default GLib MainContext owned by another thread");
        let raw = Box::into_raw(Box::new(RefCell::new(func))).cast::<c_void>();
        unsafe {
            let id = g_unix_fd_add_full(
                glib::ffi::G_PRIORITY_DEFAULT,
                fd,
                condition.into_glib(),
                trampoline::<F>,
                raw,
                destroy::<F>,
            );
            SourceId::from_glib(id)
        }
    }

    pub fn unix_signal_add_local<F: FnMut() -> ControlFlow + 'static>(
        signum: c_int,
        func: F,
    ) -> SourceId {
        unsafe extern "C" fn trampoline<F: FnMut() -> ControlFlow + 'static>(
            data: *mut c_void,
        ) -> c_int {
            let func = unsafe { &*(data as *const RefCell<F>) };
            (func.borrow_mut())().into_glib()
        }
        unsafe extern "C" fn destroy<F>(data: *mut c_void) {
            unsafe {
                let _ = Box::<RefCell<F>>::from_raw(data as *mut RefCell<F>);
            }
        }
        let context = MainContext::default();
        let _guard = context
            .acquire()
            .expect("default GLib MainContext owned by another thread");
        let raw = Box::into_raw(Box::new(RefCell::new(func))).cast::<c_void>();
        unsafe {
            let id = g_unix_signal_add_full(
                glib::ffi::G_PRIORITY_DEFAULT,
                signum,
                trampoline::<F>,
                raw,
                destroy::<F>,
            );
            SourceId::from_glib(id)
        }
    }

    pub type RequestHandler = Rc<dyn Fn(Request) -> Result<Option<String>, String>>;

    struct IpcLoopState {
        server: Server,
        client_sources: HashMap<RawFd, SourceId>,
        deadline_timer: Option<SourceId>,
        handler: RequestHandler,
    }

    /// Holds active GLib source IDs for the IPC server and removes them cleanly on drop.
    pub struct IpcWatcher {
        listener_source: Option<SourceId>,
        state: Rc<RefCell<IpcLoopState>>,
    }

    impl IpcWatcher {
        pub fn start(
            server: Server,
            handler: impl Fn(Request) -> Result<Option<String>, String> + 'static,
        ) -> Self {
            let listener_fd = server.as_raw_fd();
            let state = Rc::new(RefCell::new(IpcLoopState {
                server,
                client_sources: HashMap::new(),
                deadline_timer: None,
                handler: Rc::new(handler),
            }));
            let state_cb = state.clone();
            let listener_source =
                unix_fd_add_local(listener_fd, IOCondition::IN, move |_fd, _cond| {
                    accept_clients(&state_cb);
                    ControlFlow::Continue
                });
            Self {
                listener_source: Some(listener_source),
                state,
            }
        }
    }

    impl Drop for IpcWatcher {
        fn drop(&mut self) {
            if let Some(id) = self.listener_source.take() {
                id.remove();
            }
            let mut st = self.state.borrow_mut();
            if let Some(id) = st.deadline_timer.take() {
                id.remove();
            }
            for (_, id) in st.client_sources.drain() {
                id.remove();
            }
        }
    }

    fn accept_clients(state: &Rc<RefCell<IpcLoopState>>) {
        let accepted = {
            let mut st = state.borrow_mut();
            st.server.accept().unwrap_or_default()
        };
        for fd in accepted {
            watch_client(state, fd, Interest::Read);
        }
        arm_client_deadline(state);
    }

    fn watch_client(state: &Rc<RefCell<IpcLoopState>>, fd: RawFd, interest: Interest) {
        let cond = match interest {
            Interest::Read => IOCondition::IN | IOCondition::HUP | IOCondition::ERR,
            Interest::Write => IOCondition::OUT | IOCondition::HUP | IOCondition::ERR,
        };
        let state_cb = state.clone();
        let source_id = unix_fd_add_local(fd, cond, move |client_fd, _cond| {
            let handler = state_cb.borrow().handler.clone();
            let next = state_cb
                .borrow_mut()
                .server
                .step(client_fd, |req| handler(req));
            match next {
                Some(next_interest) if next_interest == interest => ControlFlow::Continue,
                Some(next_interest) => {
                    state_cb.borrow_mut().client_sources.remove(&client_fd);
                    watch_client(&state_cb, client_fd, next_interest);
                    ControlFlow::Break
                }
                None => {
                    state_cb.borrow_mut().client_sources.remove(&client_fd);
                    arm_client_deadline(&state_cb);
                    ControlFlow::Break
                }
            }
        });
        let mut st = state.borrow_mut();
        if let Some(old) = st.client_sources.insert(fd, source_id) {
            old.remove();
        }
    }

    fn arm_client_deadline(state: &Rc<RefCell<IpcLoopState>>) {
        let next = {
            let mut st = state.borrow_mut();
            if let Some(old) = st.deadline_timer.take() {
                old.remove();
            }
            st.server.next_deadline()
        };
        let Some(deadline) = next else {
            return;
        };
        let wait = deadline.saturating_duration_since(Instant::now());
        let state_cb = state.clone();
        let id = glib::timeout_add_local_once(wait, move || {
            let expired = {
                let mut st = state_cb.borrow_mut();
                st.deadline_timer = None;
                st.server.expire(Instant::now())
            };
            {
                let mut st = state_cb.borrow_mut();
                for fd in expired {
                    if let Some(src) = st.client_sources.remove(&fd) {
                        src.remove();
                    }
                }
            }
            arm_client_deadline(&state_cb);
        });
        state.borrow_mut().deadline_timer = Some(id);
    }

    /// One-shot deadline timer for push board expiry. Holds no timer when no entry expires.
    #[derive(Default)]
    pub struct ExpiryTimer {
        source: Rc<RefCell<Option<SourceId>>>,
    }

    impl ExpiryTimer {
        pub fn arm(&self, delay: Option<Duration>, on_expire: impl FnOnce() + 'static) {
            if let Some(old) = self.source.borrow_mut().take() {
                old.remove();
            }
            let Some(wait) = delay else {
                return;
            };
            let source = self.source.clone();
            let id = glib::timeout_add_local_once(wait, move || {
                source.borrow_mut().take();
                on_expire();
            });
            *self.source.borrow_mut() = Some(id);
        }
    }

    impl Drop for ExpiryTimer {
        fn drop(&mut self) {
            if let Some(id) = self.source.borrow_mut().take() {
                id.remove();
            }
        }
    }

    /// Watches Hyprland's `.socket2.sock` without polling and dispatches parsed events.
    pub struct HyprlandWatcher {
        source: Option<SourceId>,
    }

    impl HyprlandWatcher {
        pub fn start(events: HyprEvents, on_events: impl Fn(Vec<HyprEvent>) + 'static) -> Self {
            let fd = events.as_raw_fd();
            let events = Rc::new(RefCell::new(events));
            let source = unix_fd_add_local(
                fd,
                IOCondition::IN | IOCondition::HUP | IOCondition::ERR,
                move |_fd, _cond| match drain_hyprland_events(&mut events.borrow_mut()) {
                    Ok(batch) => {
                        if !batch.is_empty() {
                            on_events(batch);
                        }
                        ControlFlow::Continue
                    }
                    Err(_) => ControlFlow::Break,
                },
            );
            Self {
                source: Some(source),
            }
        }
    }

    impl Drop for HyprlandWatcher {
        fn drop(&mut self) {
            if let Some(id) = self.source.take() {
                id.remove();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io::Write;
    use std::os::unix::net::UnixListener;

    use islandcast_linux::hyprland::{Event, Events, MAX_EVENT_LINE};

    use super::drain_hyprland_events;

    #[test]
    fn invalid_data_re_drains_buffered_ready_events_immediately() {
        let dir = tempfile::tempdir().unwrap();
        let sock = dir.path().join(".socket2.sock");
        let listener = UnixListener::bind(&sock).unwrap();
        let mut events = Events::connect(dir.path()).unwrap();
        let (mut writer, _) = listener.accept().unwrap();

        let mut payload = Vec::new();
        payload.extend_from_slice(b"configreloaded>>\n");
        payload.extend(std::iter::repeat_n(b'x', MAX_EVENT_LINE + 64));
        payload.push(b'\n');
        payload.extend_from_slice(b"activewindowv2>>deadbeef\n");
        writer.write_all(&payload).unwrap();
        writer.flush().unwrap();

        // Poll/loop until the kernel delivers the bytes to our nonblocking client.
        let mut received = Vec::new();
        for _ in 0..10 {
            received.extend(drain_hyprland_events(&mut events).unwrap());
            if received.len() >= 2 {
                break;
            }
            std::thread::yield_now();
        }
        assert_eq!(
            received,
            vec![
                Event::ConfigReloaded,
                Event::ActiveWindowV2 {
                    address: Some("0xdeadbeef".into())
                }
            ]
        );
    }
}
