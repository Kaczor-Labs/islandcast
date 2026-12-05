use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gtk4::gdk;
use gtk4::prelude::*;
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};
use islandcast_core::island::{Appearance, pill_frame_with};
use islandcast_core::{Display as CoreDisplay, Rect as CoreRect};

use crate::island::region::{
    ENVELOPE_H, ENVELOPE_W, LayoutMode, RectInt, apply_input_region, is_built_in_connector,
    set_surface_input_region,
};

pub struct IslandWindow {
    pub window: gtk4::Window,
    current_region: Rc<RefCell<Vec<RectInt>>>,
    unexpected_resizes: Rc<Cell<usize>>,
    appearance: Rc<Cell<Appearance>>,
    layout_mode: Cell<LayoutMode>,
    preferred_monitor: Rc<RefCell<Option<String>>>,
    bound_monitor_is_built_in: Rc<Cell<bool>>,
}

impl IslandWindow {
    pub fn new(app: &gtk4::Application, appearance: Appearance, is_cairo: bool) -> Self {
        let window = gtk4::Window::builder()
            .application(app)
            .decorated(false)
            .resizable(false)
            .default_width(ENVELOPE_W)
            .default_height(ENVELOPE_H)
            .build();
        window.add_css_class("ic-envelope");
        if is_cairo {
            window.add_css_class("cairo-renderer");
        }

        window.init_layer_shell();
        window.set_namespace(Some("islandcast"));
        window.set_layer(Layer::Overlay);
        window.set_anchor(Edge::Top, true);
        window.set_exclusive_zone(0);
        window.set_keyboard_mode(KeyboardMode::None);

        let current_region: Rc<RefCell<Vec<RectInt>>> = Rc::new(RefCell::new(Vec::new()));
        let unexpected_resizes = Rc::new(Cell::new(0_usize));

        let region_for_realize = current_region.clone();
        let resizes_for_realize = unexpected_resizes.clone();
        window.connect_realize(move |win| {
            let Some(surface) = win.surface() else {
                return;
            };
            let region = region_for_realize.clone();
            let resizes = resizes_for_realize.clone();
            surface.connect_layout(move |surf, width, height| {
                // Re-apply the active input region on every layout configure.
                set_surface_input_region(surf, &region.borrow());
                if width > 1 && height > 1 && (width != ENVELOPE_W || height != ENVELOPE_H) {
                    let count = resizes.get().saturating_add(1);
                    resizes.set(count);
                    debug_assert_eq!(
                        (width, height),
                        (ENVELOPE_W, ENVELOPE_H),
                        "G-resize: unexpected envelope layout {width}x{height}"
                    );
                }
            });
        });

        let this = Self {
            window,
            current_region,
            unexpected_resizes,
            appearance: Rc::new(Cell::new(appearance)),
            layout_mode: Cell::new(LayoutMode::Floating),
            preferred_monitor: Rc::new(RefCell::new(None)),
            bound_monitor_is_built_in: Rc::new(Cell::new(false)),
        };
        this.bind_target_monitor();
        this
    }

    pub fn set_layout_mode(&self, mode: LayoutMode) {
        self.layout_mode.set(mode);
        // -1 lets a docked island cover the top bar's zone at y = 0 instead of sitting below it.
        self.window.set_exclusive_zone(match mode {
            LayoutMode::TopNotch { .. } => -1,
            LayoutMode::Floating => 0,
        });
    }

    pub fn bound_monitor_is_built_in(&self) -> bool {
        self.bound_monitor_is_built_in.get()
    }

    pub fn set_preferred_monitor(&self, connector: Option<String>) {
        *self.preferred_monitor.borrow_mut() = connector;
        self.bind_target_monitor();
    }

    pub fn bind_target_monitor(&self) -> bool {
        let Some(display) = gdk::Display::default() else {
            return false;
        };
        let monitors = display.monitors();
        let mut gdk_monitors = Vec::new();
        let mut core_displays = Vec::new();
        for idx in 0..monitors.n_items() {
            if let Some(obj) = monitors.item(idx)
                && let Ok(mon) = obj.downcast::<gdk::Monitor>()
            {
                let geom = mon.geometry();
                core_displays.push(CoreDisplay {
                    frame: CoreRect {
                        x: f64::from(geom.x()),
                        y: f64::from(geom.y()),
                        width: f64::from(geom.width()),
                        height: f64::from(geom.height()),
                    },
                    menu_bar_height: 0.0,
                    built_in: is_built_in_connector(mon.connector().as_deref()),
                });
                gdk_monitors.push(mon);
            }
        }
        let pref = self.preferred_monitor.borrow().clone();
        if let Some(wanted) = pref.as_deref()
            && let Some(mon) = gdk_monitors
                .iter()
                .find(|m| m.connector().as_deref() == Some(wanted))
        {
            self.window.set_monitor(Some(mon));
            self.bound_monitor_is_built_in
                .set(is_built_in_connector(mon.connector().as_deref()));
            return true;
        }
        let target = select_monitor_index(&core_displays, self.appearance.get());
        match target.and_then(|idx| gdk_monitors.get(idx)) {
            Some(mon) => {
                self.window.set_monitor(Some(mon));
                self.bound_monitor_is_built_in
                    .set(is_built_in_connector(mon.connector().as_deref()));
                true
            }
            None => false,
        }
    }

    pub fn connect_monitor_changes(&self, on_change: impl Fn(bool) + 'static) {
        let Some(display) = gdk::Display::default() else {
            return;
        };
        let monitors = display.monitors();
        let window = self.window.clone();
        let appearance = self.appearance.clone();
        let preferred = self.preferred_monitor.clone();
        let built_in = self.bound_monitor_is_built_in.clone();
        monitors.connect_items_changed(move |list, _, _, _| {
            let mut gdk_monitors = Vec::new();
            let mut core_displays = Vec::new();
            for idx in 0..list.n_items() {
                if let Some(obj) = list.item(idx)
                    && let Ok(mon) = obj.downcast::<gdk::Monitor>()
                {
                    let geom = mon.geometry();
                    core_displays.push(CoreDisplay {
                        frame: CoreRect {
                            x: f64::from(geom.x()),
                            y: f64::from(geom.y()),
                            width: f64::from(geom.width()),
                            height: f64::from(geom.height()),
                        },
                        menu_bar_height: 0.0,
                        built_in: is_built_in_connector(mon.connector().as_deref()),
                    });
                    gdk_monitors.push(mon);
                }
            }
            let wanted = preferred.borrow().clone();
            let preferred_mon = wanted.as_deref().and_then(|name| {
                gdk_monitors
                    .iter()
                    .find(|m| m.connector().as_deref() == Some(name))
            });
            match preferred_mon.or_else(|| {
                select_monitor_index(&core_displays, appearance.get())
                    .and_then(|idx| gdk_monitors.get(idx))
            }) {
                Some(mon) => {
                    window.set_monitor(Some(mon));
                    built_in.set(is_built_in_connector(mon.connector().as_deref()));
                    window.set_visible(true);
                    on_change(true);
                }
                None => {
                    window.set_visible(false);
                    on_change(false);
                }
            }
        });
    }

    pub fn set_input_region(&self, rects: Vec<RectInt>) {
        if *self.current_region.borrow() == rects {
            return;
        }
        *self.current_region.borrow_mut() = rects.clone();
        apply_input_region(&self.window, &rects);
    }

    pub fn force_input_region(&self, rects: Vec<RectInt>) {
        *self.current_region.borrow_mut() = rects.clone();
        apply_input_region(&self.window, &rects);
    }

    pub fn set_keyboard_exclusive(&self, exclusive: bool) {
        self.window.set_keyboard_mode(if exclusive {
            KeyboardMode::Exclusive
        } else {
            KeyboardMode::None
        });
    }

    pub fn layout_mode(&self) -> LayoutMode {
        self.layout_mode.get()
    }

    pub fn appearance(&self) -> Appearance {
        self.appearance.get()
    }

    pub fn unexpected_resizes(&self) -> usize {
        self.unexpected_resizes.get()
    }
}

fn select_monitor_index(displays: &[CoreDisplay], appearance: Appearance) -> Option<usize> {
    let frame = pill_frame_with(displays, appearance)?;
    displays
        .iter()
        .position(|d| {
            frame.x >= d.frame.x
                && frame.x < d.frame.x + d.frame.width
                && frame.y >= d.frame.y
                && frame.y < d.frame.y + d.frame.height
        })
        .or(Some(0))
}
