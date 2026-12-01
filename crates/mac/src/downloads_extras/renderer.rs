//! A fresh offscreen WebKit reader whose network access is limited to the public proxy.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::ffi::CString;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender};
use std::time::{Duration, Instant};

use block2::{DynBlock, RcBlock};
use dispatch2::DispatchQueue;
use islandcast_core::downloads_extras::Cancellation;
use islandcast_core::downloads_extras::web::{self, Article};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_foundation::{
    NSArray, NSError, NSHTTPURLResponse, NSObject, NSObjectProtocol, NSPoint, NSRect, NSSize,
    NSString, NSURL, NSURLRequest, ns_string,
};
use objc2_web_kit::{
    WKContentRuleList, WKContentRuleListStore, WKContentWorld, WKFrameInfo,
    WKInactiveSchedulingPolicy, WKNavigation, WKNavigationAction, WKNavigationActionPolicy,
    WKNavigationDelegate, WKNavigationResponse, WKNavigationResponsePolicy, WKUserScript,
    WKUserScriptInjectionTime, WKWebView, WKWebViewConfiguration, WKWebsiteDataStore,
};
use url::Url;

use super::{process, proxy::Proxy, web as http};

const EXTRACT: &str = include_str!("extract.js");
const SETTLE: Duration = Duration::from_millis(750);
const TIMEOUT: Duration = Duration::from_secs(60);

static NEXT: AtomicU64 = AtomicU64::new(0);

thread_local! {
    static READERS: RefCell<BTreeMap<u64, Reader>> = const { RefCell::new(BTreeMap::new()) };
}

struct Reader {
    view: Retained<WKWebView>,
    _delegate: Retained<Delegate>,
}

struct Lease(u64);

impl Drop for Lease {
    fn drop(&mut self) {
        let id = self.0;
        DispatchQueue::main().exec_async(move || {
            let removed = READERS.with(|views| views.borrow_mut().remove(&id));
            if let Some(reader) = removed {
                // SAFETY: execution is on the main queue and the view is retained by reader.
                unsafe {
                    reader.view.setNavigationDelegate(None);
                    reader.view.stopLoading();
                }
            }
        });
    }
}

pub(super) enum Page {
    Article(Article),
    Other { loaded: Url, pdf_mime: bool },
}

enum Navigation {
    Html,
    Other { url: Url, pdf_mime: bool },
}

type LoadResult = Result<Navigation, web::Error>;

pub(super) fn render(source: &Url, cancellation: &Cancellation) -> Result<Page, http::Error> {
    if MainThreadMarker::new().is_some() {
        return Err(
            web::Error::Rendering("webpage workers must run off the main thread".into()).into(),
        );
    }
    let deadline = Instant::now() + TIMEOUT;
    let proxy = Proxy::start(deadline)?;
    let lease = Lease(NEXT.fetch_add(1, Ordering::Relaxed));
    let id = lease.0;
    let (loaded, events) = mpsc::sync_channel(1);
    let params = Start {
        id,
        url: source.to_string(),
        port: proxy.port,
        user: proxy.username.clone(),
        password: proxy.password.clone(),
        cancel: cancellation.clone(),
        deadline,
        loaded,
    };
    DispatchQueue::main().exec_async(move || begin(params));
    let navigation = match receive(&events, deadline, cancellation)? {
        Err(web::Error::Rendering(_)) if proxy.refusal().is_some() => {
            return Err(proxy.refusal().unwrap_or(web::Error::Unresolved).into());
        }
        navigation => navigation?,
    };
    if let Navigation::Other { url, pdf_mime } = navigation {
        return Ok(Page::Other {
            loaded: url,
            pdf_mime,
        });
    }
    if deadline.saturating_duration_since(Instant::now()) <= SETTLE {
        return Err(web::Error::Timeout.into());
    }
    process::wait(SETTLE, cancellation)?;
    let (send, results) = mpsc::sync_channel(1);
    DispatchQueue::main().exec_async(move || extract(id, send));
    let article = receive(&results, deadline, cancellation)??;
    Ok(Page::Article(article))
}

fn receive<T>(
    events: &Receiver<T>,
    deadline: Instant,
    cancel: &Cancellation,
) -> Result<T, http::Error> {
    loop {
        if cancel.is_cancelled() {
            return Err(process::Error::Cancelled.into());
        }
        let remaining = deadline
            .checked_duration_since(Instant::now())
            .ok_or(web::Error::Timeout)?;
        match events.recv_timeout(remaining.min(Duration::from_millis(50))) {
            Ok(event) => return Ok(event),
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                return Err(rendering("WebKit released the operation").into());
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
    }
}

struct Start {
    id: u64,
    url: String,
    port: u16,
    user: String,
    password: String,
    cancel: Cancellation,
    deadline: Instant,
    loaded: SyncSender<LoadResult>,
}

fn begin(params: Start) {
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    let rules = [
        r"^https?://([^/@]+@)?\[",
        r"^https?://([^/@]+@)?[0-9]+(\.[0-9]+)*\.?[:/]",
        r"^https?://([^/@]+@)?0x[0-9a-f]+\.?[:/]",
        r"^https?://([^/@]+@)?[^/:.]+\.?[:/]",
        r"^https?://([^/@]+@)?[^/:]+\.localhost\.?[:/]",
        r"^https?://([^/@]+@)?[^/:]+\.local\.?[:/]",
        r"^https?://([^/@]+@)?[^/:]+\.internal\.?[:/]",
        r"^https?://([^/@]+@)?[^/:]+\.lan\.?[:/]",
        r"^https?://([^/@]+@)?[^/:]+\.home\.arpa\.?[:/]",
        r"^wss?://",
    ];
    let rules: Vec<_> = rules
        .iter()
        .map(|pattern| {
            serde_json::json!({
                "trigger": {"url-filter": pattern}, "action": {"type": "block"}
            })
        })
        .collect();
    let rules = NSString::from_str(&serde_json::Value::Array(rules).to_string());
    // SAFETY: the WebKit store is acquired on the main queue.
    let Some(store) = (unsafe { WKContentRuleListStore::defaultStore(mtm) }) else {
        let _ = params
            .loaded
            .try_send(Err(rendering("WebKit content rules are unavailable")));
        return;
    };
    let callback = RcBlock::new(move |rule: *mut WKContentRuleList, _error: *mut NSError| {
        if params.cancel.is_cancelled() || Instant::now() >= params.deadline {
            return;
        }
        // SAFETY: WebKit supplies a valid rule during this main-thread completion.
        let result = unsafe { rule.as_ref() }
            .ok_or_else(|| rendering("could not compile public address rules"));
        if let Err(error) = result.and_then(|rule| load(&params, rule, mtm)) {
            let _ = params.loaded.try_send(Err(error));
        }
    });
    // SAFETY: rule input and the retained completion block match WebKit's API.
    unsafe {
        store.compileContentRuleListForIdentifier_encodedContentRuleList_completionHandler(
            Some(ns_string!("IslandcastPublicWeb")),
            Some(&rules),
            Some(&callback),
        );
    }
}

fn load(
    params: &Start,
    rules: &WKContentRuleList,
    mtm: MainThreadMarker,
) -> Result<(), web::Error> {
    let url = NSURL::URLWithString(&NSString::from_str(&params.url)).ok_or(web::Error::Address)?;
    let proxy = configuration(params)?;
    let delegate = Delegate::alloc(mtm).set_ivars(NavigationState {
        loaded: Cell::new(false),
        result: params.loaded.clone(),
    });
    // SAFETY: WebKit objects stay on the main thread. The Network object is an Objective-C
    // object accepted by the macOS 14 data-store setter. The delegate is retained for the load.
    unsafe {
        let delegate: Retained<Delegate> = msg_send![super(delegate), init];
        let store = WKWebsiteDataStore::nonPersistentDataStore(mtm);
        let configurations = NSArray::from_retained_slice(&[proxy]);
        let _: () = msg_send![&store, setProxyConfigurations: &*configurations];
        let config = WKWebViewConfiguration::new(mtm);
        config.setWebsiteDataStore(&store);
        config
            .preferences()
            .setInactiveSchedulingPolicy(WKInactiveSchedulingPolicy::None);
        config.userContentController().addContentRuleList(rules);
        let block_direct = WKUserScript::initWithSource_injectionTime_forMainFrameOnly(
            WKUserScript::alloc(mtm),
            ns_string!(
                "for (const k of ['WebSocket','WebTransport','RTCPeerConnection','webkitRTCPeerConnection']) Object.defineProperty(globalThis,k,{value:undefined});"
            ),
            WKUserScriptInjectionTime::AtDocumentStart,
            false,
        );
        config.userContentController().addUserScript(&block_direct);
        let view = WKWebView::initWithFrame_configuration(
            WKWebView::alloc(mtm),
            NSRect::new(NSPoint::ZERO, NSSize::new(1280.0, 2200.0)),
            &config,
        );
        view.setNavigationDelegate(Some(ProtocolObject::from_ref(&*delegate)));
        view.loadRequest(&NSURLRequest::requestWithURL(&url));
        READERS.with(|views| {
            views.borrow_mut().insert(
                params.id,
                Reader {
                    view,
                    _delegate: delegate,
                },
            )
        });
    }
    Ok(())
}

#[link(name = "Network", kind = "framework")]
unsafe extern "C" {
    fn nw_endpoint_create_host(
        hostname: *const libc::c_char,
        port: *const libc::c_char,
    ) -> *mut AnyObject;
    fn nw_proxy_config_create_socksv5(endpoint: &AnyObject) -> *mut AnyObject;
    fn nw_proxy_config_set_username_and_password(
        config: &AnyObject,
        username: *const libc::c_char,
        password: *const libc::c_char,
    );
    fn nw_proxy_config_set_failover_allowed(config: &AnyObject, allowed: bool);
    fn nw_proxy_config_add_match_domain(config: &AnyObject, domain: *const libc::c_char);
}

fn configuration(params: &Start) -> Result<Retained<AnyObject>, web::Error> {
    let port =
        CString::new(params.port.to_string()).map_err(|_| rendering("invalid proxy port"))?;
    let user = CString::new(params.user.as_str()).map_err(|_| rendering("invalid proxy user"))?;
    let password = CString::new(params.password.as_str())
        .map_err(|_| rendering("invalid proxy credentials"))?;
    // SAFETY: Network exposes these Create functions as retained OS objects on macOS, with
    // Objective-C ownership. The temporary C strings live through the corresponding calls.
    unsafe {
        let endpoint = Retained::from_raw(nw_endpoint_create_host(
            c"127.0.0.1".as_ptr(),
            port.as_ptr(),
        ))
        .ok_or_else(|| rendering("could not create proxy endpoint"))?;
        let config = Retained::from_raw(nw_proxy_config_create_socksv5(&endpoint))
            .ok_or_else(|| rendering("could not create proxy configuration"))?;
        nw_proxy_config_set_username_and_password(&config, user.as_ptr(), password.as_ptr());
        nw_proxy_config_set_failover_allowed(&config, false);
        nw_proxy_config_add_match_domain(&config, c"".as_ptr());
        Ok(config)
    }
}

struct NavigationState {
    loaded: Cell<bool>,
    result: SyncSender<LoadResult>,
}

define_class!(
    // SAFETY: only WebKit on the main thread accesses this delegate's Rust state.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = NavigationState]
    struct Delegate;

    // SAFETY: NSObject provides the required NSObject protocol.
    unsafe impl NSObjectProtocol for Delegate {}

    // SAFETY: callbacks match WKNavigationDelegate's argument types and call the policy block once.
    unsafe impl WKNavigationDelegate for Delegate {
        #[unsafe(method(webView:decidePolicyForNavigationAction:decisionHandler:))]
        fn action(
            &self,
            _view: &WKWebView,
            action: &WKNavigationAction,
            decision: &DynBlock<dyn Fn(WKNavigationActionPolicy)>,
        ) {
            if self.ivars().loaded.get() {
                decision.call((WKNavigationActionPolicy::Cancel,));
                return;
            }
            // SAFETY: delegate arguments are valid for the duration of this callback.
            let (url, frame) = unsafe { (action.request().URL(), action.targetFrame()) };
            let valid = url
                .and_then(|url| url.absoluteString())
                .ok_or(web::Error::Address)
                .and_then(|url| web::public_url(&url.to_string()));
            if let Err(error) = valid {
                // SAFETY: a present frame belongs to the navigation action.
                if frame.is_some_and(|frame| unsafe { frame.isMainFrame() }) {
                    let _ = self.ivars().result.try_send(Err(error));
                }
                decision.call((WKNavigationActionPolicy::Cancel,));
            } else {
                decision.call((WKNavigationActionPolicy::Allow,));
            }
        }

        #[unsafe(method(webView:decidePolicyForNavigationResponse:decisionHandler:))]
        fn response(
            &self,
            _view: &WKWebView,
            response: &WKNavigationResponse,
            decision: &DynBlock<dyn Fn(WKNavigationResponsePolicy)>,
        ) {
            // SAFETY: response belongs to the current WebKit navigation callback.
            let (main, show, raw) = unsafe {
                (
                    response.isForMainFrame(),
                    response.canShowMIMEType(),
                    response.response(),
                )
            };
            if !main {
                decision.call((WKNavigationResponsePolicy::Allow,));
                return;
            }
            let mime = raw
                .MIMEType()
                .map(|mime| mime.to_string())
                .unwrap_or_default();
            let status = raw
                .downcast::<NSHTTPURLResponse>()
                .ok()
                .and_then(|response| {
                    u16::try_from(response.statusCode())
                        .ok()
                        .map(|status| (status, response))
                });
            let result = match status {
                Some((status, _)) if status >= 400 => Err(web::Error::Http(status)),
                Some((status, _)) if !(200..300).contains(&status) => Err(web::Error::Unsupported),
                Some(_)
                    if show && matches!(mime.as_str(), "text/html" | "application/xhtml+xml") =>
                {
                    decision.call((WKNavigationResponsePolicy::Allow,));
                    return;
                }
                Some((_, response)) => response
                    .URL()
                    .and_then(|url| url.absoluteString())
                    .ok_or(web::Error::Address)
                    .and_then(|url| web::public_url(&url.to_string()))
                    .map(|url| Navigation::Other {
                        url,
                        pdf_mime: web::pdf_type(&mime),
                    }),
                None => Err(web::Error::Unsupported),
            };
            let _ = self.ivars().result.try_send(result);
            decision.call((WKNavigationResponsePolicy::Cancel,));
        }

        #[unsafe(method(webView:didFinishNavigation:))]
        fn finished(&self, _view: &WKWebView, _navigation: Option<&WKNavigation>) {
            self.ivars().loaded.set(true);
            let _ = self.ivars().result.try_send(Ok(Navigation::Html));
        }

        #[unsafe(method(webView:didFailNavigation:withError:))]
        fn failed(&self, _view: &WKWebView, _navigation: Option<&WKNavigation>, error: &NSError) {
            let _ = self
                .ivars()
                .result
                .try_send(Err(rendering(error.localizedDescription().to_string())));
        }

        #[unsafe(method(webView:didFailProvisionalNavigation:withError:))]
        fn provisional_failed(
            &self,
            _view: &WKWebView,
            _navigation: Option<&WKNavigation>,
            error: &NSError,
        ) {
            let _ = self
                .ivars()
                .result
                .try_send(Err(rendering(error.localizedDescription().to_string())));
        }
    }
);

fn extract(id: u64, results: SyncSender<Result<Article, web::Error>>) {
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    let view = READERS.with(|views| views.borrow().get(&id).map(|view| view.view.clone()));
    let Some(view) = view else {
        return;
    };
    // SAFETY: this function is dispatched to the main queue, where the view lives.
    let loaded = unsafe { view.URL() }
        .and_then(|url| url.absoluteString())
        .map(|url| url.to_string());
    let callback = RcBlock::new(move |value: *mut AnyObject, _error: *mut NSError| {
        // SAFETY: WebKit owns the callback value for this call. The dynamic type is checked.
        let value =
            unsafe { Retained::retain(value) }.and_then(|value| value.downcast::<NSString>().ok());
        let result = value
            .ok_or_else(|| rendering("missing article extraction result"))
            .and_then(|value| from_json(&value.to_string(), loaded.as_deref()));
        let _ = results.try_send(result);
    });
    // SAFETY: the isolated content world and completion are valid for the retained main-thread view.
    unsafe {
        view.evaluateJavaScript_inFrame_inContentWorld_completionHandler(
            &NSString::from_str(EXTRACT),
            None::<&WKFrameInfo>,
            &WKContentWorld::defaultClientWorld(mtm),
            Some(&callback),
        );
    }
}

fn from_json(value: &str, loaded: Option<&str>) -> Result<Article, web::Error> {
    let data: serde_json::Value =
        serde_json::from_str(value).map_err(|error| rendering(error.to_string()))?;
    if data["blocked"] == true {
        return Err(web::Error::Challenge);
    }
    if data["tooLarge"] == true {
        return Err(web::Error::Size);
    }
    if data["readable"] != true {
        return Err(web::Error::Unreadable);
    }
    let loaded = loaded
        .ok_or(web::Error::Address)
        .and_then(web::public_url)?;
    let base = data["baseURL"]
        .as_str()
        .and_then(|url| web::public_url(url).ok())
        .unwrap_or(loaded);
    let html = data["html"].as_str().ok_or(web::Error::Unreadable)?;
    let title = data["title"].as_str().unwrap_or("").to_owned();
    let author = data["author"].as_str().unwrap_or("").to_owned();
    let published = data["published"]
        .as_str()
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let body = web::markdown_body(html, &base)?;
    Ok(Article {
        title,
        author,
        published,
        body,
    })
}

fn rendering(detail: impl Into<String>) -> web::Error {
    web::Error::Rendering(detail.into())
}
