use std::io::{self, ErrorKind};

use islandcast_linux::hyprland::{Event as HyprEvent, Events as HyprEvents};

/// Drains ready Hyprland events. On `InvalidData` (an overlong line), retries at most once per
/// wake so events already parsed into `Events::ready` are delivered immediately without letting a
/// continuous flood of overlong lines monopolize the event loop.
pub fn drain_hyprland_events(events: &mut HyprEvents) -> io::Result<Vec<HyprEvent>> {
    let mut out = Vec::new();
    let mut retried = false;
    loop {
        match events.drain() {
            Ok(batch) => {
                out.extend(batch);
                return Ok(out);
            }
            Err(error) if error.kind() == ErrorKind::InvalidData && !retried => {
                retried = true;
                continue;
            }
            Err(error) => return Err(error),
        }
    }
}

#[cfg(all(target_os = "linux", feature = "gtk"))]
pub mod glib_sources {
    use std::cell::RefCell;
    use std::collections::HashMap;
    use std::ffi::{c_int, c_uint, c_void};
    use std::io;
    use std::os::fd::{AsRawFd, RawFd};
    use std::rc::Rc;
    use std::time::{Duration, Instant};

    use glib::translate::{FromGlib, IntoGlib};
    use glib::{ControlFlow, IOCondition, MainContext, SourceId};
    use islandcast_linux::data_control::{Clip, Watcher as DataControlWatcher};
    use islandcast_linux::hyprland::{Event as HyprEvent, Events as HyprEvents};
    use islandcast_linux::ipc::{Interest, Request, Server};
    use islandcast_linux::process::{Finished, Job};
    use islandcast_linux::watch::Watch;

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
            // SAFETY: `data` was allocated as `Box<RefCell<F>>` in `unix_fd_add_local` and stays
            // alive until GLib invokes `destroy::<F>` on the same main-context thread.
            let func = unsafe { &*(data as *const RefCell<F>) };
            // SAFETY: `cond` is a valid `GIOCondition` bitmask passed by GLib.
            let cond = unsafe { IOCondition::from_glib(cond) };
            (func.borrow_mut())(fd, cond).into_glib()
        }
        unsafe extern "C" fn destroy<F>(data: *mut c_void) {
            // SAFETY: GLib calls `destroy` exactly once with the pointer produced by `Box::into_raw`.
            unsafe {
                let _ = Box::<RefCell<F>>::from_raw(data as *mut RefCell<F>);
            }
        }
        let context = MainContext::default();
        let _guard = context
            .acquire()
            .expect("default GLib MainContext owned by another thread");
        let raw = Box::into_raw(Box::new(RefCell::new(func))).cast::<c_void>();
        // SAFETY: `g_unix_fd_add_full` registers `trampoline::<F>` with matching `destroy::<F>`
        // on the default GLib `MainContext` (acquired above) and returns a valid non-zero source ID.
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
            // SAFETY: `data` was allocated as `Box<RefCell<F>>` in `unix_signal_add_local` and
            // stays alive until GLib invokes `destroy::<F>` on the same main-context thread.
            let func = unsafe { &*(data as *const RefCell<F>) };
            (func.borrow_mut())().into_glib()
        }
        unsafe extern "C" fn destroy<F>(data: *mut c_void) {
            // SAFETY: GLib calls `destroy` exactly once with the pointer produced by `Box::into_raw`.
            unsafe {
                let _ = Box::<RefCell<F>>::from_raw(data as *mut RefCell<F>);
            }
        }
        let context = MainContext::default();
        let _guard = context
            .acquire()
            .expect("default GLib MainContext owned by another thread");
        let raw = Box::into_raw(Box::new(RefCell::new(func))).cast::<c_void>();
        // SAFETY: `g_unix_signal_add_full` registers `trampoline::<F>` with matching `destroy::<F>`
        // on the default GLib `MainContext` (acquired above) and returns a valid non-zero source ID.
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
        listener_source: Option<SourceId>,
        listener_paused: bool,
        client_sources: HashMap<RawFd, SourceId>,
        deadline_timer: Option<SourceId>,
        resume_timer: Option<SourceId>,
        handler: RequestHandler,
    }

    /// Holds active GLib source IDs for the IPC server and removes them cleanly on drop.
    pub struct IpcWatcher {
        state: Rc<RefCell<IpcLoopState>>,
    }

    impl IpcWatcher {
        pub fn start(
            server: Server,
            handler: impl Fn(Request) -> Result<Option<String>, String> + 'static,
        ) -> Self {
            let state = Rc::new(RefCell::new(IpcLoopState {
                server,
                listener_source: None,
                listener_paused: false,
                client_sources: HashMap::new(),
                deadline_timer: None,
                resume_timer: None,
                handler: Rc::new(handler),
            }));
            arm_listener(&state);
            Self { state }
        }
    }

    impl Drop for IpcWatcher {
        fn drop(&mut self) {
            let mut st = self.state.borrow_mut();
            if let Some(id) = st.listener_source.take() {
                id.remove();
            }
            if let Some(id) = st.deadline_timer.take() {
                id.remove();
            }
            if let Some(id) = st.resume_timer.take() {
                id.remove();
            }
            for (_, id) in st.client_sources.drain() {
                id.remove();
            }
        }
    }

    fn arm_listener(state: &Rc<RefCell<IpcLoopState>>) {
        let listener_fd = state.borrow().server.as_raw_fd();
        let state_cb = state.clone();
        let id = unix_fd_add_local(listener_fd, IOCondition::IN, move |_fd, _cond| {
            accept_clients(&state_cb)
        });
        let mut st = state.borrow_mut();
        if let Some(old) = st.listener_source.replace(id) {
            old.remove();
        }
        if let Some(timer) = st.resume_timer.take() {
            timer.remove();
        }
        st.listener_paused = false;
    }

    /// One-shot backoff timer to resume the IPC listener after an accept error; cleared on drop or re-arm.
    fn arm_resume_timer(state: &Rc<RefCell<IpcLoopState>>) {
        if state.borrow().resume_timer.is_some() {
            return;
        }
        let state_cb = state.clone();
        let id = glib::timeout_add_local_once(Duration::from_millis(500), move || {
            state_cb.borrow_mut().resume_timer = None;
            maybe_resume_listener(&state_cb);
        });
        state.borrow_mut().resume_timer = Some(id);
    }

    fn maybe_resume_listener(state: &Rc<RefCell<IpcLoopState>>) {
        let paused = state.borrow().listener_paused;
        if paused {
            arm_listener(state);
        }
    }

    fn accept_clients(state: &Rc<RefCell<IpcLoopState>>) -> ControlFlow {
        let accepted = {
            let mut st = state.borrow_mut();
            match st.server.accept() {
                Ok(fds) => fds,
                Err(err) if err.kind() == io::ErrorKind::WouldBlock => {
                    return ControlFlow::Continue;
                }
                Err(err) => {
                    eprintln!("islandcast-ui: IPC accept failed, pausing listener: {err}");
                    st.listener_source = None;
                    st.listener_paused = true;
                    drop(st);
                    arm_resume_timer(state);
                    return ControlFlow::Break;
                }
            }
        };
        for fd in accepted {
            watch_client(state, fd, Interest::Read);
        }
        arm_client_deadline(state);
        ControlFlow::Continue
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
                    maybe_resume_listener(&state_cb);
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
            let had_expired = !expired.is_empty();
            {
                let mut st = state_cb.borrow_mut();
                for fd in expired {
                    if let Some(src) = st.client_sources.remove(&fd) {
                        src.remove();
                    }
                }
            }
            arm_client_deadline(&state_cb);
            if had_expired {
                maybe_resume_listener(&state_cb);
            }
        });
        state.borrow_mut().deadline_timer = Some(id);
    }

    /// One-shot deadline timer for push board expiry, timer/alarm wakeup, or active job timeout.
    /// Holds no timer when idle.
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
        source: Rc<RefCell<Option<SourceId>>>,
    }

    impl HyprlandWatcher {
        pub fn start(events: HyprEvents, on_events: impl Fn(Vec<HyprEvent>) + 'static) -> Self {
            let fd = events.as_raw_fd();
            let events = Rc::new(RefCell::new(events));
            let source_slot: Rc<RefCell<Option<SourceId>>> = Rc::new(RefCell::new(None));
            let source_cb = source_slot.clone();
            let id = unix_fd_add_local(
                fd,
                IOCondition::IN | IOCondition::HUP | IOCondition::ERR,
                move |_fd, _cond| match drain_hyprland_events(&mut events.borrow_mut()) {
                    Ok(batch) => {
                        if !batch.is_empty() {
                            on_events(batch);
                        }
                        ControlFlow::Continue
                    }
                    Err(err) if err.kind() == io::ErrorKind::InvalidData => {
                        eprintln!("islandcast-ui: dropped overlong Hyprland event line: {err}");
                        ControlFlow::Continue
                    }
                    Err(err) => {
                        eprintln!("islandcast-ui: Hyprland event watcher stopped: {err}");
                        source_cb.borrow_mut().take();
                        ControlFlow::Break
                    }
                },
            );
            *source_slot.borrow_mut() = Some(id);
            Self {
                source: source_slot,
            }
        }
    }

    impl Drop for HyprlandWatcher {
        fn drop(&mut self) {
            if let Some(id) = self.source.borrow_mut().take() {
                id.remove();
            }
        }
    }

    /// Watches the Wayland data-control epoll FD with zero polling and emits completed clips.
    pub struct ClipboardWatcher {
        source: Rc<RefCell<Option<SourceId>>>,
    }

    impl ClipboardWatcher {
        pub fn start(watcher: DataControlWatcher, on_clips: impl Fn(Vec<Clip>) + 'static) -> Self {
            let fd = watcher.as_raw_fd();
            let watcher = Rc::new(RefCell::new(watcher));
            let source_slot: Rc<RefCell<Option<SourceId>>> = Rc::new(RefCell::new(None));
            let source_cb = source_slot.clone();
            let id = unix_fd_add_local(
                fd,
                IOCondition::IN | IOCondition::HUP | IOCondition::ERR,
                move |_fd, _cond| match watcher.borrow_mut().drain() {
                    Ok(clips) => {
                        if !clips.is_empty() {
                            on_clips(clips);
                        }
                        ControlFlow::Continue
                    }
                    Err(err) => {
                        eprintln!("islandcast-ui: clipboard watcher stopped: {err}");
                        source_cb.borrow_mut().take();
                        ControlFlow::Break
                    }
                },
            );
            *source_slot.borrow_mut() = Some(id);
            Self {
                source: source_slot,
            }
        }
    }

    impl Drop for ClipboardWatcher {
        fn drop(&mut self) {
            if let Some(id) = self.source.borrow_mut().take() {
                id.remove();
            }
        }
    }

    /// Watches an inotify `Watch` FD with zero polling and emits changed folder paths.
    pub struct DirWatcher {
        source: Rc<RefCell<Option<SourceId>>>,
    }

    impl DirWatcher {
        pub fn start(watch: Watch, on_changed: impl Fn(Vec<std::path::PathBuf>) + 'static) -> Self {
            let fd = watch.as_raw_fd();
            let watch = Rc::new(RefCell::new(watch));
            let source_slot: Rc<RefCell<Option<SourceId>>> = Rc::new(RefCell::new(None));
            let source_cb = source_slot.clone();
            let id = unix_fd_add_local(
                fd,
                IOCondition::IN | IOCondition::HUP | IOCondition::ERR,
                move |_fd, _cond| match watch.borrow_mut().drain() {
                    Ok(paths) => {
                        if !paths.is_empty() {
                            on_changed(paths);
                        }
                        ControlFlow::Continue
                    }
                    Err(err) => {
                        eprintln!("islandcast-ui: dir watcher stopped: {err}");
                        source_cb.borrow_mut().take();
                        ControlFlow::Break
                    }
                },
            );
            *source_slot.borrow_mut() = Some(id);
            Self {
                source: source_slot,
            }
        }
    }

    impl Drop for DirWatcher {
        fn drop(&mut self) {
            if let Some(id) = self.source.borrow_mut().take() {
                id.remove();
            }
        }
    }

    type JobCallback = Box<dyn FnOnce(io::Result<Finished>)>;

    /// Runs one `islandcast_linux::process::Job` on its epoll FD with a single deadline timeout.
    pub struct JobHandle {
        source: Rc<RefCell<Option<SourceId>>>,
        timeout: Rc<ExpiryTimer>,
    }

    impl JobHandle {
        pub fn start(job: Job, on_done: impl FnOnce(io::Result<Finished>) + 'static) -> Self {
            let fd = job.as_raw_fd();
            let wait = job.deadline().saturating_duration_since(Instant::now());
            let job_slot = Rc::new(RefCell::new(Some(job)));
            let source_slot: Rc<RefCell<Option<SourceId>>> = Rc::new(RefCell::new(None));
            let timeout = Rc::new(ExpiryTimer::default());
            let cb_slot: Rc<RefCell<Option<JobCallback>>> =
                Rc::new(RefCell::new(Some(Box::new(on_done))));

            let job_fd = job_slot.clone();
            let src_fd = source_slot.clone();
            let timeout_fd = timeout.clone();
            let cb_fd = cb_slot.clone();
            let id = unix_fd_add_local(
                fd,
                IOCondition::IN | IOCondition::HUP | IOCondition::ERR,
                move |_fd, _cond| {
                    let result = {
                        let mut guard = job_fd.borrow_mut();
                        match guard.as_mut() {
                            Some(j) => j.drain(),
                            None => return ControlFlow::Break,
                        }
                    };
                    match result {
                        Ok(None) => ControlFlow::Continue,
                        Ok(Some(finished)) => {
                            job_fd.borrow_mut().take();
                            src_fd.borrow_mut().take();
                            timeout_fd.arm(None, || {});
                            if let Some(cb) = cb_fd.borrow_mut().take() {
                                cb(Ok(finished));
                            }
                            ControlFlow::Break
                        }
                        Err(err) => {
                            job_fd.borrow_mut().take();
                            src_fd.borrow_mut().take();
                            timeout_fd.arm(None, || {});
                            if let Some(cb) = cb_fd.borrow_mut().take() {
                                cb(Err(err));
                            }
                            ControlFlow::Break
                        }
                    }
                },
            );
            *source_slot.borrow_mut() = Some(id);

            let job_to = job_slot;
            let src_to = source_slot.clone();
            let cb_to = cb_slot;
            timeout.arm(Some(wait), move || {
                if let Some(src) = src_to.borrow_mut().take() {
                    src.remove();
                }
                if let Some(job) = job_to.borrow_mut().take() {
                    let res = job.kill();
                    if let Some(cb) = cb_to.borrow_mut().take() {
                        cb(res);
                    }
                }
            });

            Self {
                source: source_slot,
                timeout,
            }
        }
    }

    impl Drop for JobHandle {
        fn drop(&mut self) {
            if let Some(id) = self.source.borrow_mut().take() {
                id.remove();
            }
            self.timeout.arm(None, || {});
        }
    }

    /// 1-second UI tick driven ONLY while a live page (Now Playing, Timer, System) is visible.
    /// Stops immediately on `stop()` or `Drop` so zero wakes happen at rest.
    #[derive(Default)]
    pub struct VisibleTicker {
        source: Rc<RefCell<Option<SourceId>>>,
        active: Rc<RefCell<bool>>,
    }

    impl VisibleTicker {
        pub fn start(&self, interval: Duration, on_tick: impl Fn() + 'static) {
            self.stop();
            *self.active.borrow_mut() = true;
            let cb: Rc<dyn Fn()> = Rc::new(on_tick);
            schedule_next_tick(self.source.clone(), self.active.clone(), interval, cb);
        }

        pub fn stop(&self) {
            *self.active.borrow_mut() = false;
            if let Some(id) = self.source.borrow_mut().take() {
                id.remove();
            }
        }
    }

    impl Drop for VisibleTicker {
        fn drop(&mut self) {
            self.stop();
        }
    }

    fn schedule_next_tick(
        source: Rc<RefCell<Option<SourceId>>>,
        active: Rc<RefCell<bool>>,
        interval: Duration,
        cb: Rc<dyn Fn()>,
    ) {
        if let Some(old) = source.borrow_mut().take() {
            old.remove();
        }
        let source_next = source.clone();
        let active_next = active.clone();
        let id = glib::timeout_add_local_once(interval, move || {
            source_next.borrow_mut().take();
            if !*active_next.borrow() {
                return;
            }
            cb();
            if *active_next.borrow() {
                schedule_next_tick(source_next, active_next, interval, cb);
            }
        });
        *source.borrow_mut() = Some(id);
    }

    /// One-shot countdown tick armed ONLY while a running timer is displayed on the collapsed pill.
    /// Disarmed immediately when idle, paused, finished, or when the island opens (0 wakes at rest).
    #[derive(Default)]
    pub struct PillTickTimer {
        source: Rc<RefCell<Option<SourceId>>>,
    }

    impl PillTickTimer {
        pub fn arm(&self, delay: Option<Duration>, on_tick: impl FnOnce() + 'static) {
            if let Some(old) = self.source.borrow_mut().take() {
                old.remove();
            }
            let Some(pill_wait) = delay else {
                return;
            };
            let source = self.source.clone();
            let id = glib::timeout_add_local_once(pill_wait, move || {
                source.borrow_mut().take();
                on_tick();
            });
            *self.source.borrow_mut() = Some(id);
        }
    }

    impl Drop for PillTickTimer {
        fn drop(&mut self) {
            if let Some(id) = self.source.borrow_mut().take() {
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

    #[cfg(all(target_os = "linux", feature = "gtk"))]
    #[gtk4::test]
    fn hyprland_watcher_eof_break_then_drop_does_not_panic() {
        let dir = tempfile::tempdir().unwrap();
        let sock = dir.path().join(".socket2.sock");
        let listener = UnixListener::bind(&sock).unwrap();
        let events = Events::connect(dir.path()).unwrap();
        let (writer, _) = listener.accept().unwrap();
        drop(writer); // Immediate EOF on .socket2.sock

        let watcher = super::glib_sources::HyprlandWatcher::start(events, |_| {});
        let ctx = glib::MainContext::default();
        for _ in 0..20 {
            if !ctx.iteration(false) {
                break;
            }
        }
        // Dropping after the callback returned ControlFlow::Break must not panic in SourceId::remove.
        drop(watcher);
    }

    #[test]
    fn invalid_data_retry_is_bounded_to_one_per_wake() {
        let dir = tempfile::tempdir().unwrap();
        let sock = dir.path().join(".socket2.sock");
        let listener = UnixListener::bind(&sock).unwrap();
        let mut events = Events::connect(dir.path()).unwrap();
        let (mut writer, _) = listener.accept().unwrap();

        let mut payload = Vec::new();
        for _ in 0..2 {
            payload.extend(std::iter::repeat_n(b'y', MAX_EVENT_LINE + 64));
            payload.push(b'\n');
        }
        payload.extend_from_slice(b"configreloaded>>\n");
        writer.write_all(&payload).unwrap();
        writer.flush().unwrap();

        // First call retries once after the first overlong line, then returns InvalidData on the
        // second overlong line instead of looping unboundedly.
        let first = drain_hyprland_events(&mut events);
        assert!(
            matches!(first, Err(ref e) if e.kind() == std::io::ErrorKind::InvalidData),
            "expected bounded InvalidData after 1 retry, got {first:?}"
        );
        // Next wake drains the valid event cleanly.
        let mut received = Vec::new();
        for _ in 0..10 {
            if let Ok(batch) = drain_hyprland_events(&mut events) {
                received.extend(batch);
                if !received.is_empty() {
                    break;
                }
            }
            std::thread::yield_now();
        }
        assert_eq!(received, vec![Event::ConfigReloaded]);
    }
}
