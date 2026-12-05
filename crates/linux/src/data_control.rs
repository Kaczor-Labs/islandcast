//! Clipboard watching through `ext-data-control-v1`, or `zwlr-data-control-v1` where the
//! compositor lacks it, on a pure-Rust Wayland connection: no libwayland is linked. The host
//! watches one descriptor; `drain` hands out each new selection as text or an image.
//!
//! The choice of type and the bounded pipe read are plain code and build everywhere; the
//! Wayland connection itself is Linux only.

use std::fs::File;
use std::io::{self, ErrorKind, Read};
use std::os::fd::{AsFd, OwnedFd};

use rustix::fs::{OFlags, fcntl_getfl, fcntl_setfl};

/// The largest selection kept. A larger one is dropped whole, never cut.
pub const MAX_PAYLOAD: usize = 16 * 1024 * 1024;
/// Offered by a selection Islandcast itself sets, so the watcher never records its own copy.
pub const SELF_MARKER: &str = "application/x-islandcast-source";
/// Offered by password managers for a secret; such a selection is never read.
const SECRET_HINT: &str = "x-kde-passwordManagerHint";

const TEXT_TYPES: &[&str] = &[
    "text/plain;charset=utf-8",
    "text/plain",
    "UTF8_STRING",
    "STRING",
    "TEXT",
];
const IMAGE_TYPES: &[&str] = &[
    "image/png",
    "image/jpeg",
    "image/webp",
    "image/gif",
    "image/bmp",
];

/// One new clipboard selection.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Clip {
    Text(String),
    Image { mime: String, bytes: Vec<u8> },
}

/// The offered type to read, as the source spelled it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Choice {
    Text(String),
    Image(String),
}

/// Text first, in `TEXT_TYPES` order; else the first image type in `IMAGE_TYPES` order, then
/// any `image/` type. `None` for Islandcast's own selection, a password manager's secret, or
/// an offer with neither.
pub fn choose(types: &[String]) -> Option<Choice> {
    if types.iter().any(|offered| is_marker(offered)) {
        return None;
    }
    let find = |wanted: &[&str]| {
        wanted.iter().find_map(|want| {
            types
                .iter()
                .find(|offered| offered.eq_ignore_ascii_case(want))
                .cloned()
        })
    };
    if let Some(text) = find(TEXT_TYPES) {
        return Some(Choice::Text(text));
    }
    find(IMAGE_TYPES)
        .or_else(|| {
            types
                .iter()
                .find(|offered| {
                    offered
                        .get(..6)
                        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("image/"))
                })
                .cloned()
        })
        .map(Choice::Image)
}

fn is_marker(mime: &str) -> bool {
    mime.eq_ignore_ascii_case(SELF_MARKER) || mime.eq_ignore_ascii_case(SECRET_HINT)
}

/// Types kept per offer; a source offering more is cut off at this many. A marker is noted
/// however late it comes.
#[cfg(any(target_os = "linux", test))]
const MAX_TYPES: usize = 64;
/// Offers announced but not yet named by a selection event. Older ones are destroyed first.
#[cfg(any(target_os = "linux", test))]
const MAX_PENDING: usize = 16;

/// What the watcher needs of an offer object.
#[cfg(any(target_os = "linux", test))]
trait OfferHandle {
    type Key: PartialEq;
    fn key(&self) -> Self::Key;
    fn destroy(&self);
}

/// The types one offer announced.
#[cfg(any(target_os = "linux", test))]
#[derive(Debug, Default)]
struct Offered {
    types: Vec<String>,
    marked: bool,
}

#[cfg(any(target_os = "linux", test))]
impl Offered {
    fn push(&mut self, mime: String) {
        if is_marker(&mime) {
            self.marked = true;
        } else if self.types.len() < MAX_TYPES {
            self.types.push(mime);
        }
    }

    fn choice(&self) -> Option<Choice> {
        if self.marked {
            None
        } else {
            choose(&self.types)
        }
    }
}

/// The offers between `data_offer` and the selection events that name them. A compositor may
/// announce several offers before naming any, for the clipboard and the primary selection
/// alike, so a selection event takes only its own offer.
#[cfg(any(target_os = "linux", test))]
#[derive(Debug)]
struct Ledger<O> {
    pending: Vec<(O, Offered)>,
    /// The newest clipboard selection not yet taken: `Some(None)` when it was cleared.
    selection: Option<Option<(O, Offered)>>,
}

#[cfg(any(target_os = "linux", test))]
impl<O> Default for Ledger<O> {
    fn default() -> Self {
        Self {
            pending: Vec::new(),
            selection: None,
        }
    }
}

#[cfg(any(target_os = "linux", test))]
impl<O: OfferHandle> Ledger<O> {
    fn offered(&mut self, offer: O) {
        if self.pending.len() >= MAX_PENDING {
            self.pending.remove(0).0.destroy();
        }
        self.pending.push((offer, Offered::default()));
    }

    fn typed(&mut self, key: &O::Key, mime: String) {
        if let Some((_, offered)) = self
            .pending
            .iter_mut()
            .find(|(offer, _)| offer.key() == *key)
        {
            offered.push(mime);
        }
    }

    fn take(&mut self, offer: O) -> (O, Offered) {
        let key = offer.key();
        match self
            .pending
            .iter()
            .position(|(pending, _)| pending.key() == key)
        {
            Some(index) => self.pending.remove(index),
            None => (offer, Offered::default()),
        }
    }

    /// A clipboard selection replaces one not yet taken, whose offer is destroyed.
    fn selected(&mut self, offer: Option<O>) {
        let current = offer.map(|offer| self.take(offer));
        if let Some((old, _)) = self.selection.take().flatten() {
            old.destroy();
        }
        self.selection = Some(current);
    }

    /// The primary selection is not watched: its offer is destroyed at once.
    fn primary(&mut self, offer: Option<O>) {
        if let Some(offer) = offer {
            self.take(offer).0.destroy();
        }
    }

    fn take_selection(&mut self) -> Option<Option<(O, Offered)>> {
        self.selection.take()
    }

    fn clear(&mut self) {
        for (offer, _) in self.pending.drain(..) {
            offer.destroy();
        }
        if let Some((offer, _)) = self.selection.take().flatten() {
            offer.destroy();
        }
    }
}

/// The clip for a finished read; `None` when the source sent nothing. Text that is not UTF-8
/// keeps its readable parts.
pub fn decode(choice: &Choice, bytes: Vec<u8>) -> Option<Clip> {
    if bytes.is_empty() {
        return None;
    }
    Some(match choice {
        Choice::Text(_) => Clip::Text(
            String::from_utf8(bytes)
                .unwrap_or_else(|error| String::from_utf8_lossy(error.as_bytes()).into_owned()),
        ),
        Choice::Image(mime) => Clip::Image {
            mime: mime.clone(),
            bytes,
        },
    })
}

#[derive(Debug, PartialEq, Eq)]
pub enum Step {
    /// The source has not closed its end yet.
    Pending,
    /// The source closed its end; `None` when it sent nothing.
    Done(Option<Clip>),
    /// Past the limit; the read is abandoned.
    Oversized,
}

/// The read end of one offer's pipe, read without blocking.
#[derive(Debug)]
pub struct Transfer {
    pipe: File,
    choice: Choice,
    bytes: Vec<u8>,
    limit: usize,
}

impl Transfer {
    /// # Errors
    ///
    /// The pipe cannot be made nonblocking.
    pub fn new(pipe: OwnedFd, choice: Choice, limit: usize) -> io::Result<Self> {
        let flags = fcntl_getfl(&pipe)?;
        fcntl_setfl(&pipe, flags | OFlags::NONBLOCK)?;
        Ok(Self {
            pipe: File::from(pipe),
            choice,
            bytes: Vec::new(),
            limit,
        })
    }

    /// Reads what is there.
    ///
    /// # Errors
    ///
    /// Read errors other than "would block".
    pub fn step(&mut self) -> io::Result<Step> {
        let mut chunk = [0_u8; 65536];
        loop {
            match self.pipe.read(&mut chunk) {
                Ok(0) => {
                    return Ok(Step::Done(decode(
                        &self.choice,
                        std::mem::take(&mut self.bytes),
                    )));
                }
                Ok(read) if read > self.limit.saturating_sub(self.bytes.len()) => {
                    return Ok(Step::Oversized);
                }
                Ok(read) => self.bytes.extend_from_slice(&chunk[..read]),
                Err(error) if error.kind() == ErrorKind::Interrupted => {}
                Err(error) if error.kind() == ErrorKind::WouldBlock => return Ok(Step::Pending),
                Err(error) => return Err(error),
            }
        }
    }
}

impl AsFd for Transfer {
    fn as_fd(&self) -> std::os::fd::BorrowedFd<'_> {
        self.pipe.as_fd()
    }
}

#[cfg(target_os = "linux")]
pub use watcher::Watcher;

#[cfg(target_os = "linux")]
mod watcher {
    use std::io::{self, ErrorKind};
    use std::os::fd::{AsFd, AsRawFd, BorrowedFd, OwnedFd, RawFd};

    use rustix::event::epoll::{self, EventData, EventFlags};
    use rustix::pipe::{PipeFlags, pipe_with};
    use wayland_client::backend::{ObjectId, WaylandError};
    use wayland_client::protocol::{wl_callback, wl_registry, wl_seat};
    use wayland_client::{
        Connection, Dispatch, EventQueue, Proxy, QueueHandle, delegate_noop, event_created_child,
    };
    use wayland_protocols::ext::data_control::v1::client::{
        ext_data_control_device_v1 as ext_device, ext_data_control_manager_v1 as ext_manager,
        ext_data_control_offer_v1 as ext_offer,
    };
    use wayland_protocols_wlr::data_control::v1::client::{
        zwlr_data_control_device_v1 as wlr_device, zwlr_data_control_manager_v1 as wlr_manager,
        zwlr_data_control_offer_v1 as wlr_offer,
    };

    use super::{Choice, Clip, Ledger, MAX_PAYLOAD, OfferHandle, Offered, Step, Transfer};

    #[derive(Clone, Debug)]
    enum Offer {
        Ext(ext_offer::ExtDataControlOfferV1),
        Wlr(wlr_offer::ZwlrDataControlOfferV1),
    }

    impl OfferHandle for Offer {
        type Key = ObjectId;

        fn key(&self) -> ObjectId {
            match self {
                Self::Ext(offer) => offer.id(),
                Self::Wlr(offer) => offer.id(),
            }
        }

        fn destroy(&self) {
            match self {
                Self::Ext(offer) => offer.destroy(),
                Self::Wlr(offer) => offer.destroy(),
            }
        }
    }

    impl Offer {
        fn receive(&self, mime: String, fd: BorrowedFd<'_>) {
            match self {
                Self::Ext(offer) => offer.receive(mime, fd),
                Self::Wlr(offer) => offer.receive(mime, fd),
            }
        }
    }

    #[derive(Debug)]
    enum Device {
        Ext(ext_device::ExtDataControlDeviceV1),
        Wlr(wlr_device::ZwlrDataControlDeviceV1),
    }

    #[derive(Debug, Default)]
    struct State {
        seat: Option<wl_seat::WlSeat>,
        ext: Option<ext_manager::ExtDataControlManagerV1>,
        wlr: Option<wlr_manager::ZwlrDataControlManagerV1>,
        device: Option<Device>,
        offers: Ledger<Offer>,
        unsupported: bool,
        finished: bool,
    }

    impl State {
        /// After the first sync every global is known, so `ext` can win over `wlr`.
        fn bind_device(&mut self, qh: &QueueHandle<Self>) {
            self.device = match (&self.seat, &self.ext, &self.wlr) {
                (Some(seat), Some(ext), _) => Some(Device::Ext(ext.get_data_device(seat, qh, ()))),
                (Some(seat), None, Some(wlr)) => {
                    Some(Device::Wlr(wlr.get_data_device(seat, qh, ())))
                }
                _ => None,
            };
            self.unsupported = self.device.is_none();
        }
    }

    impl Dispatch<wl_registry::WlRegistry, ()> for State {
        fn event(
            state: &mut Self,
            registry: &wl_registry::WlRegistry,
            event: wl_registry::Event,
            _: &(),
            _: &Connection,
            qh: &QueueHandle<Self>,
        ) {
            let wl_registry::Event::Global {
                name, interface, ..
            } = event
            else {
                return;
            };
            match interface.as_str() {
                "wl_seat" if state.seat.is_none() => {
                    state.seat = Some(registry.bind(name, 1, qh, ()));
                }
                "ext_data_control_manager_v1" if state.ext.is_none() => {
                    state.ext = Some(registry.bind(name, 1, qh, ()));
                }
                "zwlr_data_control_manager_v1" if state.wlr.is_none() => {
                    state.wlr = Some(registry.bind(name, 1, qh, ()));
                }
                _ => {}
            }
        }
    }

    impl Dispatch<wl_callback::WlCallback, ()> for State {
        fn event(
            state: &mut Self,
            _: &wl_callback::WlCallback,
            event: wl_callback::Event,
            _: &(),
            _: &Connection,
            qh: &QueueHandle<Self>,
        ) {
            if let wl_callback::Event::Done { .. } = event {
                state.bind_device(qh);
            }
        }
    }

    delegate_noop!(State: ignore wl_seat::WlSeat);
    delegate_noop!(State: ext_manager::ExtDataControlManagerV1);
    delegate_noop!(State: wlr_manager::ZwlrDataControlManagerV1);

    macro_rules! family {
        ($device:ident, $offer:ident, $wrap:path) => {
            impl Dispatch<$device::ExtOrWlrDevice, ()> for State {
                fn event(
                    state: &mut Self,
                    device: &$device::ExtOrWlrDevice,
                    event: $device::Event,
                    _: &(),
                    _: &Connection,
                    _: &QueueHandle<Self>,
                ) {
                    match event {
                        $device::Event::DataOffer { id } => state.offers.offered($wrap(id)),
                        $device::Event::Selection { id } => state.offers.selected(id.map($wrap)),
                        $device::Event::PrimarySelection { id } => {
                            state.offers.primary(id.map($wrap))
                        }
                        $device::Event::Finished => {
                            state.finished = true;
                            state.device = None;
                            device.destroy();
                        }
                        _ => {}
                    }
                }

                event_created_child!(State, $device::ExtOrWlrDevice, [
                    $device::EVT_DATA_OFFER_OPCODE => ($offer::ExtOrWlrOffer, ()),
                ]);
            }

            impl Dispatch<$offer::ExtOrWlrOffer, ()> for State {
                fn event(
                    state: &mut Self,
                    offer: &$offer::ExtOrWlrOffer,
                    event: $offer::Event,
                    _: &(),
                    _: &Connection,
                    _: &QueueHandle<Self>,
                ) {
                    if let $offer::Event::Offer { mime_type } = event {
                        state.offers.typed(&offer.id(), mime_type);
                    }
                }
            }
        };
    }

    mod ext_names {
        pub use super::ext_device::ExtDataControlDeviceV1 as ExtOrWlrDevice;
        pub use super::ext_device::{EVT_DATA_OFFER_OPCODE, Event};
    }
    mod ext_offer_names {
        pub use super::ext_offer::Event;
        pub use super::ext_offer::ExtDataControlOfferV1 as ExtOrWlrOffer;
    }
    mod wlr_names {
        pub use super::wlr_device::ZwlrDataControlDeviceV1 as ExtOrWlrDevice;
        pub use super::wlr_device::{EVT_DATA_OFFER_OPCODE, Event};
    }
    mod wlr_offer_names {
        pub use super::wlr_offer::Event;
        pub use super::wlr_offer::ZwlrDataControlOfferV1 as ExtOrWlrOffer;
    }

    family!(ext_names, ext_offer_names, Offer::Ext);
    family!(wlr_names, wlr_offer_names, Offer::Wlr);

    fn wayland(error: WaylandError) -> io::Error {
        match error {
            WaylandError::Io(error) => error,
            WaylandError::Protocol(error) => io::Error::other(error.to_string()),
        }
    }

    /// The clipboard of the first seat. Read it when its descriptor is readable.
    pub struct Watcher {
        connection: Connection,
        queue: EventQueue<State>,
        state: State,
        epoll: OwnedFd,
        transfer: Option<Transfer>,
    }

    impl std::fmt::Debug for Watcher {
        fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            formatter
                .debug_struct("Watcher")
                .field("state", &self.state)
                .field("transfer", &self.transfer)
                .finish_non_exhaustive()
        }
    }

    impl Watcher {
        /// Connects to `WAYLAND_DISPLAY` and asks for the globals without waiting for them.
        ///
        /// # Errors
        ///
        /// No Wayland socket can be reached.
        pub fn connect() -> io::Result<Self> {
            let connection = Connection::connect_to_env()
                .map_err(|error| io::Error::new(ErrorKind::NotFound, error))?;
            let queue = connection.new_event_queue();
            let qh = queue.handle();
            let display = connection.display();
            display.get_registry(&qh, ());
            display.sync(&qh, ());
            let epoll = epoll::create(epoll::CreateFlags::CLOEXEC)?;
            epoll::add(
                &epoll,
                connection.backend().poll_fd(),
                EventData::new_u64(0),
                EventFlags::IN,
            )?;
            let watcher = Self {
                connection,
                queue,
                state: State::default(),
                epoll,
                transfer: None,
            };
            watcher.flush()?;
            Ok(watcher)
        }

        fn flush(&self) -> io::Result<()> {
            match self.connection.flush() {
                Err(WaylandError::Io(error)) if error.kind() == ErrorKind::WouldBlock => Ok(()),
                result => result.map_err(wayland),
            }
        }

        /// The selections completed since the last call, without waiting. A selection is
        /// skipped when it is empty, over `MAX_PAYLOAD`, Islandcast's own, a secret, or
        /// neither text nor an image, and when a newer one replaces it mid-read.
        ///
        /// # Errors
        ///
        /// `Unsupported` when the compositor offers neither protocol or no seat; an error when
        /// the device is finished or the connection fails. The host then drops the watcher.
        pub fn drain(&mut self) -> io::Result<Vec<Clip>> {
            if let Some(guard) = self.queue.prepare_read() {
                match guard.read() {
                    Err(WaylandError::Io(error)) if error.kind() == ErrorKind::WouldBlock => {}
                    result => {
                        result.map_err(wayland)?;
                    }
                }
            }
            self.queue
                .dispatch_pending(&mut self.state)
                .map_err(io::Error::other)?;
            if self.state.unsupported {
                return Err(io::Error::new(
                    ErrorKind::Unsupported,
                    "the compositor offers no data-control protocol or no seat",
                ));
            }
            if self.state.finished {
                return Err(io::Error::other("the data-control device was finished"));
            }
            if let Some(selection) = self.state.offers.take_selection() {
                self.transfer = None;
                if let Some((offer, offered)) = selection {
                    let transfer = self.receive(&offer, &offered);
                    offer.destroy();
                    self.transfer = transfer?;
                }
            }
            self.flush()?;
            let mut clips = Vec::new();
            if let Some(transfer) = self.transfer.as_mut() {
                match transfer.step()? {
                    Step::Pending => {}
                    Step::Done(clip) => {
                        clips.extend(clip);
                        self.transfer = None;
                    }
                    Step::Oversized => self.transfer = None,
                }
            }
            Ok(clips)
        }

        fn receive(&self, offer: &Offer, offered: &Offered) -> io::Result<Option<Transfer>> {
            let Some(choice) = offered.choice() else {
                return Ok(None);
            };
            let mime = match &choice {
                Choice::Text(mime) | Choice::Image(mime) => mime.clone(),
            };
            let (read, write) = pipe_with(PipeFlags::CLOEXEC)?;
            // The request keeps its own copy of the write end until it is sent.
            offer.receive(mime, write.as_fd());
            drop(write);
            let transfer = Transfer::new(read, choice, MAX_PAYLOAD)?;
            epoll::add(
                &self.epoll,
                &transfer,
                EventData::new_u64(1),
                EventFlags::IN,
            )?;
            Ok(Some(transfer))
        }
    }

    impl Drop for Watcher {
        fn drop(&mut self) {
            self.state.offers.clear();
            match self.state.device.take() {
                Some(Device::Ext(device)) => device.destroy(),
                Some(Device::Wlr(device)) => device.destroy(),
                None => {}
            }
            let _ = self.connection.flush();
        }
    }

    impl AsFd for Watcher {
        fn as_fd(&self) -> BorrowedFd<'_> {
            self.epoll.as_fd()
        }
    }

    impl AsRawFd for Watcher {
        fn as_raw_fd(&self) -> RawFd {
            self.epoll.as_raw_fd()
        }
    }
}

#[cfg(test)]
mod tests;
