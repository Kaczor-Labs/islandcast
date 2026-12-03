//! aria2 RPC, network interfaces, and the macOS torrent associations.

use std::collections::BTreeMap;
use std::ffi::CStr;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::ptr::NonNull;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use base64::Engine as _;
use block2::RcBlock;
use islandcast_core::downloads_extras::Cancellation;
use islandcast_core::downloads_extras::media::Tool;
use islandcast_core::downloads_extras::torrent::{
    Association, Associations, BondedPair, Error, Handler, Input, Interface, InterfaceSnapshot,
    METADATA_LIMIT, Sample, SampleState, System, Transfer,
};
use islandcast_core::downloads_extras::web::public_url;
use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2_app_kit::NSWorkspace;
use objc2_core_foundation::{CFArray, CFRetained, CFString, CFType};
use objc2_foundation::{NSBundle, NSError, NSFileManager, NSString, NSURL, ns_string};
use objc2_uniform_type_identifiers::UTType;
use serde_json::{Value, json};
use tempfile::NamedTempFile;

use super::{find_tool, process, rpc_http::Connection, web};

/// Storage and network options captured when a new aria2 session starts.
#[derive(Clone, Debug)]
pub struct Directories {
    pub downloads: PathBuf,
    pub state: PathBuf,
}

/// One local aria2 session, with its process kept private until the last job finishes.
pub struct Aria2 {
    directories: Directories,
    bonding: bool,
    session: Option<Session>,
}

impl std::fmt::Debug for Aria2 {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Aria2")
            .field("running", &self.session.is_some())
            .finish_non_exhaustive()
    }
}

struct Session {
    child: process::Group,
    port: u16,
    secret: String,
    _configuration: NamedTempFile,
    connection: Option<Connection>,
}

impl Aria2 {
    /// Creates an idle worker and stores the directories chosen by the app.
    pub fn new(directories: Directories) -> Self {
        Self {
            directories,
            bonding: false,
            session: None,
        }
    }

    /// Sets whether the next new session should try Wi-Fi and iPhone bonding.
    pub fn set_bonding(&mut self, bonding: bool) {
        self.bonding = bonding;
    }
}

impl System for Aria2 {
    fn read(&mut self, input: &Input) -> Result<Vec<u8>, Error> {
        read_metadata(input, &Cancellation::default())
    }

    fn start(&mut self) -> Result<Option<BondedPair>, Error> {
        let path = find_tool(Tool::Aria2).ok_or(Error::MissingTool)?;
        let pair = self
            .bonding
            .then(|| with_interfaces(BondedPair::select))
            .flatten();
        self.session = Some(
            Session::start(&path, &self.directories, pair.as_ref()).map_err(|_| Error::Start)?,
        );
        Ok(pair)
    }

    fn add(&mut self, transfer: &Transfer) -> Result<String, Error> {
        let session = self.session.as_mut().ok_or(Error::Stopped)?;
        let options = json!({"seed-time":"0"});
        let (method, arguments) = match transfer {
            Transfer::Magnet(url) => ("addUri", vec![json!([url]), options]),
            Transfer::Metadata(bytes) => (
                "addTorrent",
                vec![
                    json!(base64::engine::general_purpose::STANDARD.encode(bytes)),
                    json!([]),
                    options,
                ],
            ),
        };
        session
            .rpc(method, arguments)?
            .as_str()
            .map(str::to_owned)
            .ok_or(Error::Start)
    }

    fn sample(&mut self, gid: &str) -> Result<Option<Sample>, Error> {
        let session = self.session.as_mut().ok_or(Error::Stopped)?;
        if session.child.status().map_err(transfer_error)?.is_some() {
            return Err(Error::Exited);
        }
        let fields = json!([
            "status",
            "completedLength",
            "totalLength",
            "downloadSpeed",
            "connections",
            "numSeeders",
            "files",
            "followedBy",
            "errorMessage",
            // The torrent's name, once a magnet's metadata arrives
            // (Tinycast/Features/…/Downloads/Service/Aria2Session.swift:70).
            "bittorrent"
        ]);
        let result = match session.rpc("tellStatus", vec![json!(gid), fields]) {
            Ok(result) => result,
            Err(Error::Transfer(_)) => return Ok(None),
            Err(error) => return Err(error),
        };
        let number = |name| {
            result
                .get(name)
                .and_then(Value::as_str)
                .and_then(|v| v.parse::<u64>().ok())
                .unwrap_or(0)
        };
        let state = match result["status"].as_str() {
            Some("complete") => {
                if let Some(next) = result["followedBy"].get(0).and_then(Value::as_str) {
                    SampleState::Follow(next.into())
                } else {
                    SampleState::Finished
                }
            }
            Some("error") => SampleState::Failed(
                result["errorMessage"]
                    .as_str()
                    .unwrap_or("aria2 transfer failed")
                    .into(),
            ),
            Some("removed") => SampleState::Cancelled,
            _ => SampleState::Active,
        };
        let paths = result["files"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|file| {
                let path = file["path"].as_str()?;
                (!path.is_empty() && file["selected"].as_str() != Some("false"))
                    .then(|| PathBuf::from(path))
            })
            .collect();
        Ok(Some(Sample {
            transferred: number("completedLength"),
            total: number("totalLength"),
            speed: number("downloadSpeed"),
            peers: number("connections").max(number("numSeeders")),
            paths,
            name: result["bittorrent"]["info"]["name"]
                .as_str()
                .map(str::to_owned),
            state,
        }))
    }

    fn cancel(&mut self, gid: &str) {
        if let Some(session) = self.session.as_mut() {
            let _ = session.rpc("forceRemove", vec![json!(gid)]);
        }
    }

    fn release(&mut self, gid: &str) {
        if let Some(session) = self.session.as_mut() {
            let _ = session.rpc("removeDownloadResult", vec![json!(gid)]);
        }
    }

    fn stop(&mut self) {
        if let Some(mut session) = self.session.take() {
            let _ = session.rpc("forceShutdown", Vec::new());
            session.child.stop();
        }
    }

    fn quarantine(&mut self, paths: &[PathBuf]) -> Vec<PathBuf> {
        let Ok(root) = self.directories.downloads.canonicalize() else {
            return Vec::new();
        };
        let mut results = Vec::new();
        for path in paths {
            let Ok(path) = path.canonicalize() else {
                continue;
            };
            if !path.starts_with(&root)
                || path == root
                || !path.is_file()
                || results.contains(&path)
            {
                continue;
            }
            let mut command = Command::new("/usr/bin/xattr");
            command
                .args(["-w", "com.apple.quarantine", "0081;00000000;Islandcast;"])
                .arg(&path);
            let _ = process::run(
                &mut command,
                Duration::from_secs(5),
                &Cancellation::default(),
                process::Capture::Tail(1024),
                |_| {},
            );
            results.push(path);
        }
        results
    }

    fn pair_is_live(&self, pair: &BondedPair) -> bool {
        with_interfaces(|interfaces| pair.is_live(interfaces))
    }
}

/// Reads a torrent file through the same bounds and address checks as the legacy session.
pub fn read_metadata(input: &Input, cancel: &Cancellation) -> Result<Vec<u8>, Error> {
    match input {
        Input::File(file) => {
            let meta = fs::metadata(file).map_err(transfer_error)?;
            if !meta.is_file() || meta.len() > METADATA_LIMIT as u64 {
                return Err(Error::NoInput);
            }
            let mut data = Vec::new();
            File::open(file)
                .map_err(transfer_error)?
                .take(METADATA_LIMIT as u64 + 1)
                .read_to_end(&mut data)
                .map_err(transfer_error)?;
            if data.len() > METADATA_LIMIT {
                return Err(Error::NoInput);
            }
            Ok(data)
        }
        Input::Remote(url) => {
            let url = public_url(url).map_err(transfer_error)?;
            let reply = web::pinned(
                &url,
                Instant::now() + Duration::from_secs(30),
                web::Body::Full(METADATA_LIMIT),
                cancel,
            )
            .map_err(transfer_error)?;
            if !(200..300).contains(&reply.status) {
                return Err(Error::NoInput);
            }
            Ok(reply.body)
        }
        Input::Magnet(_) => Err(Error::NoInput),
    }
}

/// Fixed aria2 options for every session.
const SESSION_ARGS: &[&str] = &[
    "--daemon=false",
    "--quiet=true",
    "--enable-rpc=true",
    "--rpc-listen-all=false",
    "--rpc-allow-origin-all=false",
    "--rpc-max-request-size=32M",
    "--disable-ipv6=true",
    "--bt-max-peers=200",
    "--max-connection-per-server=16",
    "--split=16",
    "--max-concurrent-downloads=16",
    "--file-allocation=none",
    "--continue=true",
    "--allow-overwrite=false",
    "--auto-file-renaming=false",
    "--check-integrity=false",
    "--follow-torrent=mem",
    "--bt-save-metadata=false",
    "--enable-dht=true",
    "--dht-entry-point=dht.transmissionbt.com:6881",
    "--seed-time=0",
];

impl Session {
    fn start(
        path: &Path,
        directories: &Directories,
        pair: Option<&BondedPair>,
    ) -> io::Result<Self> {
        fs::create_dir_all(&directories.downloads)?;
        fs::create_dir_all(&directories.state)?;
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let port = listener.local_addr()?.port();
        let mut random = [0; 32];
        getrandom::fill(&mut random).map_err(|error| io::Error::other(error.to_string()))?;
        let secret = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(random);
        let mut configuration = NamedTempFile::new_in(&directories.state)?;
        writeln!(&mut configuration, "rpc-secret={secret}")?;
        configuration.as_file().sync_all()?;
        let mut command = super::tool_command(path);
        command
            .arg(option("--conf-path=", configuration.path()))
            .args(SESSION_ARGS)
            .arg(format!("--rpc-listen-port={port}"))
            .arg(format!("--stop-with-process={}", std::process::id()))
            .arg(option("--dir=", &directories.downloads))
            .arg(option(
                "--dht-file-path=",
                &directories.state.join("dht.dat"),
            ))
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        if let Some(pair) = pair {
            command.arg(pair.argument());
        }
        drop(listener);
        let child = process::Group::spawn(&mut command)?;
        let mut session = Self {
            child,
            port,
            secret,
            _configuration: configuration,
            connection: None,
        };
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            if session.child.status()?.is_some() {
                break;
            }
            if session.rpc("getVersion", Vec::new()).is_ok() {
                return Ok(session);
            }
            std::thread::sleep(Duration::from_millis(40));
        }
        Err(io::Error::other("aria2 RPC did not start"))
    }

    fn rpc(&mut self, method: &str, values: Vec<Value>) -> Result<Value, Error> {
        if self.child.status().map_err(transfer_error)?.is_some() {
            return Err(Error::Exited);
        }
        let mut params = vec![json!(format!("token:{}", self.secret))];
        params.extend(values);
        let data = json!({"jsonrpc":"2.0", "id":"islandcast", "method":format!("aria2.{method}"), "params":params});
        let request = serde_json::to_vec(&data).map_err(transfer_error)?;
        if self.connection.is_none() {
            let pid = self.child.id();
            let connection =
                Connection::open(self.port, |local, peer| verify_peer(pid, local, peer))
                    .map_err(transfer_error)?;
            if self.child.status().map_err(transfer_error)?.is_some() {
                return Err(Error::Exited);
            }
            self.connection = Some(connection);
        }
        let response = self
            .connection
            .as_mut()
            .ok_or(Error::Stopped)?
            .post(&request);
        if !matches!(response, Ok((_, true))) {
            self.connection = None;
        }
        let (reply, _) = response.map_err(transfer_error)?;
        let body: Value = serde_json::from_slice(&reply).map_err(transfer_error)?;
        if let Some(error) = body["error"]["message"].as_str() {
            return Err(Error::Rpc(error.into()));
        }
        body.get("result")
            .cloned()
            .ok_or_else(|| Error::Transfer("invalid aria2 RPC response".into()))
    }
}

fn verify_peer(pid: u32, local: SocketAddr, peer: SocketAddr) -> io::Result<()> {
    let result = process::run(
        Command::new("/usr/sbin/lsof").args([
            "-nP",
            "-a",
            "-p",
            &pid.to_string(),
            &format!("-i4TCP:{}", peer.port()),
            "-sTCP:ESTABLISHED",
            "-Fn",
        ]),
        Duration::from_secs(1),
        &Cancellation::default(),
        process::Capture::Limited(8192),
        |_| {},
    );
    let expected = format!("n{peer}->{local}");
    if result.status.is_ok_and(|status| status.success())
        && String::from_utf8_lossy(&result.stdout)
            .lines()
            .any(|line| line == expected)
    {
        Ok(())
    } else {
        Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "could not verify the aria2 RPC connection",
        ))
    }
}

fn option(prefix: &str, path: &Path) -> std::ffi::OsString {
    let mut option = std::ffi::OsString::from(prefix);
    option.push(path);
    option
}

fn transfer_error(error: impl std::fmt::Display) -> Error {
    Error::Transfer(error.to_string())
}

#[link(name = "SystemConfiguration", kind = "framework")]
unsafe extern "C" {
    fn SCNetworkInterfaceCopyAll() -> Option<NonNull<CFArray<CFType>>>;
    fn SCNetworkInterfaceGetBSDName(interface: &CFType) -> Option<NonNull<CFString>>;
    fn SCNetworkInterfaceGetInterfaceType(interface: &CFType) -> Option<NonNull<CFString>>;
    fn SCNetworkInterfaceGetLocalizedDisplayName(interface: &CFType) -> Option<NonNull<CFString>>;
    static kSCNetworkInterfaceTypeIEEE80211: &'static CFString;
}

pub(super) fn with_interfaces<T>(read: impl FnOnce(&[Interface]) -> T) -> T {
    static SNAPSHOT: LazyLock<Mutex<InterfaceSnapshot>> = LazyLock::new(Mutex::default);
    let mut snapshot = SNAPSHOT.lock().expect("interface snapshot poisoned");
    read(snapshot.read(Instant::now(), interfaces))
}

/// Reads the active IPv4 interfaces and their SystemConfiguration types.
fn interfaces() -> Vec<Interface> {
    let addresses = addresses();
    // SAFETY: CopyAll returns an owned CFArray containing only SCNetworkInterface objects.
    let Some(interfaces) =
        (unsafe { SCNetworkInterfaceCopyAll().map(|value| CFRetained::from_raw(value)) })
    else {
        return Vec::new();
    };
    interfaces
        .iter()
        .filter_map(|interface| {
            // SAFETY: each function receives an SCNetworkInterface and its borrowed results are used immediately.
            unsafe {
                let name = SCNetworkInterfaceGetBSDName(&interface)?
                    .as_ref()
                    .to_string();
                let wifi = SCNetworkInterfaceGetInterfaceType(&interface)
                    .is_some_and(|kind| kind.as_ref() == kSCNetworkInterfaceTypeIEEE80211);
                let hardware_port = SCNetworkInterfaceGetLocalizedDisplayName(&interface)
                    .map_or_else(String::new, |port| port.as_ref().to_string());
                Some(Interface {
                    addresses: addresses.get(&name).cloned().unwrap_or_default(),
                    name,
                    wifi,
                    hardware_port,
                })
            }
        })
        .collect()
}

fn addresses() -> BTreeMap<String, Vec<Ipv4Addr>> {
    let mut first = std::ptr::null_mut();
    let mut addresses = BTreeMap::<String, Vec<Ipv4Addr>>::new();
    // SAFETY: getifaddrs writes an allocated list to this pointer on success.
    if unsafe { libc::getifaddrs(&mut first) } != 0 {
        return addresses;
    }
    struct List(*mut libc::ifaddrs);
    impl Drop for List {
        fn drop(&mut self) {
            // SAFETY: this is the head returned by the successful getifaddrs call.
            unsafe { libc::freeifaddrs(self.0) };
        }
    }
    let list = List(first);
    let mut current = list.0;
    // SAFETY: the list owns all nodes, addresses and interface names for this traversal.
    unsafe {
        while let Some(node) = current.as_ref() {
            current = node.ifa_next;
            if node.ifa_addr.is_null()
                || node.ifa_name.is_null()
                || node.ifa_flags & libc::IFF_UP as u32 == 0
            {
                continue;
            }
            if i32::from((*node.ifa_addr).sa_family) != libc::AF_INET {
                continue;
            }
            let name = CStr::from_ptr(node.ifa_name).to_string_lossy().into_owned();
            let address = (*node.ifa_addr.cast::<libc::sockaddr_in>())
                .sin_addr
                .s_addr
                .to_ne_bytes();
            addresses
                .entry(name)
                .or_default()
                .push(Ipv4Addr::from(address));
        }
    }
    addresses
}

/// Launch Services discovery and association changes for a bundled app.
#[derive(Clone, Copy, Debug, Default)]
pub struct LaunchServices;

/// The running app bundle's Launch Services identity, when bundled.
pub fn bundle_id() -> Option<String> {
    NSBundle::mainBundle()
        .bundleIdentifier()
        .map(|id| id.to_string())
}

fn targets(association: Association) -> Target {
    match association {
        Association::Magnet => Target::Url(NSURL::URLWithString(ns_string!("magnet:"))),
        Association::TorrentFile => Target::Type(UTType::importedTypeWithIdentifier(ns_string!(
            "org.bittorrent.torrent"
        ))),
    }
}

enum Target {
    Url(Option<Retained<NSURL>>),
    Type(Retained<UTType>),
}

fn handler(url: &NSURL) -> Option<Handler> {
    let bundle_id = NSBundle::bundleWithURL(url)?
        .bundleIdentifier()?
        .to_string();
    let name = url.path().map(|path| {
        NSFileManager::defaultManager()
            .displayNameAtPath(&path)
            .to_string()
    });
    Some(Handler { bundle_id, name })
}

impl Associations for LaunchServices {
    fn current(&self, association: Association) -> Option<Handler> {
        let workspace = NSWorkspace::sharedWorkspace();
        let url = match targets(association) {
            Target::Url(url) => workspace.URLForApplicationToOpenURL(&*url?),
            Target::Type(kind) => workspace.URLForApplicationToOpenContentType(&kind),
        }?;
        handler(&url)
    }

    fn candidates(&self, association: Association) -> Vec<Handler> {
        let workspace = NSWorkspace::sharedWorkspace();
        let urls = match targets(association) {
            Target::Url(Some(url)) => workspace.URLsForApplicationsToOpenURL(&url),
            Target::Url(None) => return Vec::new(),
            Target::Type(kind) => workspace.URLsForApplicationsToOpenContentType(&kind),
        };
        urls.iter().filter_map(|url| handler(&url)).collect()
    }

    fn set(&mut self, association: Association, bundle_id: &str) -> Result<(), Error> {
        if MainThreadMarker::new().is_some() {
            return Err(Error::Claim);
        }
        let workspace = NSWorkspace::sharedWorkspace();
        let bundle = NSBundle::mainBundle();
        let app = if bundle
            .bundleIdentifier()
            .is_some_and(|id| id.to_string() == bundle_id)
        {
            bundle.bundleURL()
        } else {
            workspace
                .URLForApplicationWithBundleIdentifier(&NSString::from_str(bundle_id))
                .ok_or(Error::Claim)?
        };
        let (send, receive) = std::sync::mpsc::sync_channel(1);
        let callback = RcBlock::new(move |error: *mut NSError| {
            let _ = send.try_send(error.is_null());
        });
        match targets(association) {
            Target::Url(_) => workspace
                .setDefaultApplicationAtURL_toOpenURLsWithScheme_completionHandler(
                    &app,
                    ns_string!("magnet"),
                    Some(&callback),
                ),
            Target::Type(kind) => workspace
                .setDefaultApplicationAtURL_toOpenContentType_completionHandler(
                    &app,
                    &kind,
                    Some(&callback),
                ),
        }
        if receive.recv_timeout(Duration::from_secs(30)) == Ok(true) {
            Ok(())
        } else {
            Err(Error::Claim)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn session_keeps_existing_files() {
        assert!(SESSION_ARGS.contains(&"--allow-overwrite=false"));
        assert!(SESSION_ARGS.contains(&"--check-integrity=false"));
    }

    #[test]
    fn remote_rejects_private_urls() {
        let mut aria2 = Aria2::new(Directories {
            downloads: PathBuf::new(),
            state: PathBuf::new(),
        });
        for url in [
            "http://127.0.0.1/a.torrent",
            "http://192.168.1.1/a.torrent",
            "http://localhost/a.torrent",
        ] {
            let error = aria2.read(&Input::Remote(url.into())).unwrap_err();
            assert_eq!(
                error.to_string(),
                islandcast_core::downloads_extras::web::Error::Private.to_string(),
                "{url}"
            );
        }
    }
}
