// Protocol interface definitions derived from hyprland-protocols
// (https://github.com/hyprwm/hyprland-protocols),
// protocols/hyprland-focus-grab-v1.xml, BSD-3-Clause (see NOTICE.md).
//
// Spoken over GTK's own Wayland connection via raw pointers and dlopen(RTLD_NOLOAD) so no
// workspace crate links libwayland-client directly or enables gdk4-wayland/wayland_crate.

use std::cell::Cell;
use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::ptr::{self, NonNull};
use std::rc::Rc;
use std::sync::OnceLock;

use gdk4_wayland::WaylandDisplay;
use gdk4_wayland::prelude::WaylandSurfaceExtManual;
use gtk4::gdk;
use gtk4::prelude::Cast;

const WL_MARSHAL_FLAG_DESTROY: u32 = 1 << 0;
const WL_DISPLAY_GET_REGISTRY: u32 = 1;
const WL_REGISTRY_BIND: u32 = 0;

const MGR_CREATE_GRAB: u32 = 0;
const MGR_DESTROY: u32 = 1;
const GRAB_ADD_SURFACE: u32 = 0;
const GRAB_REMOVE_SURFACE: u32 = 1;
const GRAB_COMMIT: u32 = 2;
const GRAB_DESTROY: u32 = 3;

#[repr(C)]
struct WlMessage {
    name: *const c_char,
    signature: *const c_char,
    types: *const *const WlInterface,
}

#[repr(C)]
struct WlInterface {
    name: *const c_char,
    version: c_int,
    method_count: c_int,
    methods: *const WlMessage,
    event_count: c_int,
    events: *const WlMessage,
}

#[repr(C)]
#[derive(Copy, Clone)]
union WlArgument {
    u: u32,
    s: *const c_char,
    o: *mut c_void,
}

#[repr(C)]
struct WlRegistryListener {
    global: extern "C" fn(*mut c_void, *mut c_void, u32, *const c_char, u32),
    global_remove: extern "C" fn(*mut c_void, *mut c_void, u32),
}

#[repr(C)]
struct FocusGrabListener {
    cleared: extern "C" fn(*mut c_void, *mut c_void),
}

struct WaylandApi {
    wl_proxy_marshal_array_flags: unsafe extern "C" fn(
        *mut c_void,
        u32,
        *const WlInterface,
        u32,
        u32,
        *mut WlArgument,
    ) -> *mut c_void,
    wl_proxy_add_listener:
        unsafe extern "C" fn(*mut c_void, *const *const c_void, *mut c_void) -> c_int,
    wl_proxy_destroy: unsafe extern "C" fn(*mut c_void),
    wl_proxy_get_version: unsafe extern "C" fn(*mut c_void) -> u32,
    wl_proxy_create_wrapper: unsafe extern "C" fn(*mut c_void) -> *mut c_void,
    wl_proxy_wrapper_destroy: unsafe extern "C" fn(*mut c_void),
    wl_proxy_set_queue: unsafe extern "C" fn(*mut c_void, *mut c_void),
    wl_display_create_queue: unsafe extern "C" fn(*mut c_void) -> *mut c_void,
    wl_event_queue_destroy: unsafe extern "C" fn(*mut c_void),
    wl_display_roundtrip_queue: unsafe extern "C" fn(*mut c_void, *mut c_void) -> c_int,
    wl_display_flush: unsafe extern "C" fn(*mut c_void) -> c_int,
    wl_registry_interface: *const WlInterface,
    mgr_interface: *const WlInterface,
    grab_interface: *const WlInterface,
}

// SAFETY: WaylandApi holds only immutable function pointers and static interface descriptors.
unsafe impl Sync for WaylandApi {}
unsafe impl Send for WaylandApi {}

static API: OnceLock<Result<WaylandApi, String>> = OnceLock::new();

unsafe fn load_sym<T>(handle: *mut c_void, name: &CStr) -> Result<T, String> {
    let ptr = unsafe { libc::dlsym(handle, name.as_ptr()) };
    if ptr.is_null() {
        return Err(format!("dlsym({name:?}) returned null"));
    }
    Ok(unsafe { std::mem::transmute_copy(&ptr) })
}

fn cstr_leak(s: &str) -> *const c_char {
    CString::new(s).expect("static CStr").into_raw() as *const c_char
}

fn api() -> Result<&'static WaylandApi, String> {
    API.get_or_init(|| unsafe {
        let lib_name = c"libwayland-client.so.0";
        let handle = libc::dlopen(lib_name.as_ptr(), libc::RTLD_NOLOAD | libc::RTLD_LAZY);
        if handle.is_null() {
            return Err("libwayland-client.so.0 not loaded".into());
        }

        let wl_registry_interface: *const WlInterface = load_sym(handle, c"wl_registry_interface")?;
        let wl_surface_interface: *const WlInterface = load_sym(handle, c"wl_surface_interface")?;

        let surface_types = Box::leak(Box::new([wl_surface_interface])).as_ptr();
        let empty_types = Box::leak(Box::new([ptr::null::<WlInterface>()])).as_ptr();

        let grab_methods = Box::leak(Box::new([
            WlMessage {
                name: cstr_leak("add_surface"),
                signature: cstr_leak("o"),
                types: surface_types,
            },
            WlMessage {
                name: cstr_leak("remove_surface"),
                signature: cstr_leak("o"),
                types: surface_types,
            },
            WlMessage {
                name: cstr_leak("commit"),
                signature: cstr_leak(""),
                types: empty_types,
            },
            WlMessage {
                name: cstr_leak("destroy"),
                signature: cstr_leak(""),
                types: empty_types,
            },
        ]))
        .as_ptr();
        let grab_events = Box::leak(Box::new([WlMessage {
            name: cstr_leak("cleared"),
            signature: cstr_leak(""),
            types: empty_types,
        }]))
        .as_ptr();

        let grab_interface: *const WlInterface = Box::leak(Box::new(WlInterface {
            name: cstr_leak("hyprland_focus_grab_v1"),
            version: 1,
            method_count: 4,
            methods: grab_methods,
            event_count: 1,
            events: grab_events,
        }));

        let create_grab_types = Box::leak(Box::new([grab_interface])).as_ptr();
        let mgr_methods = Box::leak(Box::new([
            WlMessage {
                name: cstr_leak("create_grab"),
                signature: cstr_leak("n"),
                types: create_grab_types,
            },
            WlMessage {
                name: cstr_leak("destroy"),
                signature: cstr_leak(""),
                types: empty_types,
            },
        ]))
        .as_ptr();

        let mgr_interface: *const WlInterface = Box::leak(Box::new(WlInterface {
            name: cstr_leak("hyprland_focus_grab_manager_v1"),
            version: 1,
            method_count: 2,
            methods: mgr_methods,
            event_count: 0,
            events: ptr::null(),
        }));

        Ok(WaylandApi {
            wl_proxy_marshal_array_flags: load_sym(handle, c"wl_proxy_marshal_array_flags")?,
            wl_proxy_add_listener: load_sym(handle, c"wl_proxy_add_listener")?,
            wl_proxy_destroy: load_sym(handle, c"wl_proxy_destroy")?,
            wl_proxy_get_version: load_sym(handle, c"wl_proxy_get_version")?,
            wl_proxy_create_wrapper: load_sym(handle, c"wl_proxy_create_wrapper")?,
            wl_proxy_wrapper_destroy: load_sym(handle, c"wl_proxy_wrapper_destroy")?,
            wl_proxy_set_queue: load_sym(handle, c"wl_proxy_set_queue")?,
            wl_display_create_queue: load_sym(handle, c"wl_display_create_queue")?,
            wl_event_queue_destroy: load_sym(handle, c"wl_event_queue_destroy")?,
            wl_display_roundtrip_queue: load_sym(handle, c"wl_display_roundtrip_queue")?,
            wl_display_flush: load_sym(handle, c"wl_display_flush")?,
            wl_registry_interface,
            mgr_interface,
            grab_interface,
        })
    })
    .as_ref()
    .map_err(Clone::clone)
}

struct RegistrySearch {
    global_name: Option<u32>,
    global_version: u32,
}

extern "C" fn on_registry_global(
    data: *mut c_void,
    _registry: *mut c_void,
    name: u32,
    interface: *const c_char,
    version: u32,
) {
    if interface.is_null() {
        return;
    }
    let iface = unsafe { CStr::from_ptr(interface) };
    if iface.to_bytes() == b"hyprland_focus_grab_manager_v1" {
        let state = unsafe { &mut *(data as *mut RegistrySearch) };
        state.global_name = Some(name);
        state.global_version = version;
    }
}

extern "C" fn on_registry_global_remove(_data: *mut c_void, _registry: *mut c_void, _name: u32) {}

static REGISTRY_LISTENER: WlRegistryListener = WlRegistryListener {
    global: on_registry_global,
    global_remove: on_registry_global_remove,
};

struct GrabCallbackData {
    alive: Rc<Cell<bool>>,
    on_cleared: Rc<dyn Fn()>,
}

extern "C" fn on_grab_cleared(data: *mut c_void, _grab: *mut c_void) {
    if data.is_null() {
        return;
    }
    let cb = unsafe { &*(data as *const GrabCallbackData) };
    let alive = cb.alive.clone();
    let on_cleared = cb.on_cleared.clone();
    glib::idle_add_local_once(move || {
        if alive.get() {
            on_cleared();
        }
    });
}

static GRAB_LISTENER: FocusGrabListener = FocusGrabListener {
    cleared: on_grab_cleared,
};

pub struct FocusGrabManager {
    display: NonNull<c_void>,
    proxy: NonNull<c_void>,
}

pub struct FocusGrab {
    display: NonNull<c_void>,
    proxy: NonNull<c_void>,
    callback: *mut GrabCallbackData,
}

impl FocusGrabManager {
    /// Binds `hyprland_focus_grab_manager_v1` if running under Hyprland; returns `None` elsewhere.
    pub fn from_display(display: &gdk::Display) -> Option<Self> {
        let wl_display = display.downcast_ref::<WaylandDisplay>()?.wl_display_raw()?;
        Self::bind(wl_display).ok()
    }

    pub fn bind(display: NonNull<c_void>) -> Result<Self, String> {
        let a = api()?;
        unsafe {
            let queue = (a.wl_display_create_queue)(display.as_ptr());
            if queue.is_null() {
                return Err("wl_display_create_queue returned null".into());
            }
            let wrapper = (a.wl_proxy_create_wrapper)(display.as_ptr());
            if wrapper.is_null() {
                (a.wl_event_queue_destroy)(queue);
                return Err("wl_proxy_create_wrapper returned null".into());
            }
            (a.wl_proxy_set_queue)(wrapper, queue);

            let mut get_reg_args = [WlArgument { o: ptr::null_mut() }];
            let reg = (a.wl_proxy_marshal_array_flags)(
                wrapper,
                WL_DISPLAY_GET_REGISTRY,
                a.wl_registry_interface,
                (a.wl_proxy_get_version)(wrapper),
                0,
                get_reg_args.as_mut_ptr(),
            );
            if reg.is_null() {
                (a.wl_proxy_wrapper_destroy)(wrapper);
                (a.wl_event_queue_destroy)(queue);
                return Err("wl_display.get_registry returned null".into());
            }

            let mut search = RegistrySearch {
                global_name: None,
                global_version: 0,
            };
            (a.wl_proxy_add_listener)(
                reg,
                (&raw const REGISTRY_LISTENER).cast::<*const c_void>(),
                (&raw mut search).cast::<c_void>(),
            );
            let rt = (a.wl_display_roundtrip_queue)(display.as_ptr(), queue);
            if rt < 0 {
                (a.wl_proxy_destroy)(reg);
                (a.wl_proxy_wrapper_destroy)(wrapper);
                (a.wl_event_queue_destroy)(queue);
                return Err(format!("wl_display_roundtrip_queue failed: {rt}"));
            }

            let Some(name) = search.global_name else {
                (a.wl_proxy_destroy)(reg);
                (a.wl_proxy_wrapper_destroy)(wrapper);
                (a.wl_event_queue_destroy)(queue);
                return Err("hyprland_focus_grab_manager_v1 not advertised".into());
            };
            let ver = search.global_version.min(1);
            let mut bind_args = [
                WlArgument { u: name },
                WlArgument {
                    s: (*a.mgr_interface).name,
                },
                WlArgument { u: ver },
                WlArgument { o: ptr::null_mut() },
            ];
            let mgr = (a.wl_proxy_marshal_array_flags)(
                reg,
                WL_REGISTRY_BIND,
                a.mgr_interface,
                ver,
                0,
                bind_args.as_mut_ptr(),
            );
            if !mgr.is_null() {
                // Attach manager to GTK's default queue so child grabs dispatch cleared on GTK's loop.
                (a.wl_proxy_set_queue)(mgr, ptr::null_mut());
            }

            (a.wl_proxy_destroy)(reg);
            (a.wl_proxy_wrapper_destroy)(wrapper);
            (a.wl_event_queue_destroy)(queue);

            let Some(proxy) = NonNull::new(mgr) else {
                return Err("wl_registry.bind returned null".into());
            };
            Ok(Self { display, proxy })
        }
    }

    pub fn create_grab<F: Fn() + 'static>(&self, on_cleared: F) -> Result<FocusGrab, String> {
        let a = api()?;
        unsafe {
            let mut args = [WlArgument { o: ptr::null_mut() }];
            let grab = (a.wl_proxy_marshal_array_flags)(
                self.proxy.as_ptr(),
                MGR_CREATE_GRAB,
                a.grab_interface,
                1,
                0,
                args.as_mut_ptr(),
            );
            let Some(proxy) = NonNull::new(grab) else {
                return Err("create_grab returned null".into());
            };
            let callback = Box::into_raw(Box::new(GrabCallbackData {
                alive: Rc::new(Cell::new(true)),
                on_cleared: Rc::new(on_cleared),
            }));
            let rc = (a.wl_proxy_add_listener)(
                proxy.as_ptr(),
                (&raw const GRAB_LISTENER).cast::<*const c_void>(),
                callback.cast::<c_void>(),
            );
            if rc != 0 {
                let _ = Box::from_raw(callback);
                (a.wl_proxy_marshal_array_flags)(
                    proxy.as_ptr(),
                    GRAB_DESTROY,
                    ptr::null(),
                    1,
                    WL_MARSHAL_FLAG_DESTROY,
                    ptr::null_mut(),
                );
                return Err(format!("wl_proxy_add_listener failed: {rc}"));
            }
            Ok(FocusGrab {
                display: self.display,
                proxy,
                callback,
            })
        }
    }
}

impl Drop for FocusGrabManager {
    fn drop(&mut self) {
        if let Ok(a) = api() {
            unsafe {
                (a.wl_proxy_marshal_array_flags)(
                    self.proxy.as_ptr(),
                    MGR_DESTROY,
                    ptr::null(),
                    1,
                    WL_MARSHAL_FLAG_DESTROY,
                    ptr::null_mut(),
                );
                let _ = (a.wl_display_flush)(self.display.as_ptr());
            }
        }
    }
}

impl FocusGrab {
    pub fn add_surface(&self, wl_surface: NonNull<c_void>) -> Result<(), String> {
        let a = api()?;
        unsafe {
            let mut args = [WlArgument {
                o: wl_surface.as_ptr(),
            }];
            (a.wl_proxy_marshal_array_flags)(
                self.proxy.as_ptr(),
                GRAB_ADD_SURFACE,
                ptr::null(),
                1,
                0,
                args.as_mut_ptr(),
            );
        }
        Ok(())
    }

    pub fn remove_surface(&self, wl_surface: NonNull<c_void>) -> Result<(), String> {
        let a = api()?;
        unsafe {
            let mut args = [WlArgument {
                o: wl_surface.as_ptr(),
            }];
            (a.wl_proxy_marshal_array_flags)(
                self.proxy.as_ptr(),
                GRAB_REMOVE_SURFACE,
                ptr::null(),
                1,
                0,
                args.as_mut_ptr(),
            );
        }
        Ok(())
    }

    pub fn add_surface_from_gdk(&self, surface: &gdk::Surface) -> Result<(), String> {
        let raw = gdk_wl_surface_raw(surface).ok_or_else(|| "not a Wayland surface".to_owned())?;
        self.add_surface(raw)
    }

    pub fn remove_surface_from_gdk(&self, surface: &gdk::Surface) -> Result<(), String> {
        let raw = gdk_wl_surface_raw(surface).ok_or_else(|| "not a Wayland surface".to_owned())?;
        self.remove_surface(raw)
    }

    pub fn commit(&self) -> Result<(), String> {
        let a = api()?;
        unsafe {
            (a.wl_proxy_marshal_array_flags)(
                self.proxy.as_ptr(),
                GRAB_COMMIT,
                ptr::null(),
                1,
                0,
                ptr::null_mut(),
            );
            let _ = (a.wl_display_flush)(self.display.as_ptr());
        }
        Ok(())
    }
}

impl Drop for FocusGrab {
    fn drop(&mut self) {
        unsafe {
            (*self.callback).alive.set(false);
        }
        if let Ok(a) = api() {
            unsafe {
                (a.wl_proxy_marshal_array_flags)(
                    self.proxy.as_ptr(),
                    GRAB_DESTROY,
                    ptr::null(),
                    1,
                    WL_MARSHAL_FLAG_DESTROY,
                    ptr::null_mut(),
                );
                let _ = (a.wl_display_flush)(self.display.as_ptr());
            }
        }
        unsafe {
            let _ = Box::from_raw(self.callback);
        }
    }
}

fn gdk_wl_surface_raw(surface: &gdk::Surface) -> Option<NonNull<c_void>> {
    surface
        .downcast_ref::<gdk4_wayland::WaylandSurface>()
        .and_then(|s| s.wl_surface_raw())
}
