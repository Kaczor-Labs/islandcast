use std::cell::{Cell, RefCell};

use glib::subclass::prelude::*;
use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use gtk4::{gdk, graphene, gsk};
use islandcast_core::island::spring::Morph;

use crate::island::region::{ENVELOPE_H, ENVELOPE_W, RectInt};
use crate::style_tokens;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub radius: f32,
}

impl Frame {
    pub fn from_rect(rect: RectInt, radius: f32) -> Self {
        Self {
            x: rect.x as f32,
            y: rect.y as f32,
            width: rect.width as f32,
            height: rect.height as f32,
            radius,
        }
    }

    pub fn pill(rect: RectInt) -> Self {
        Self::from_rect(rect, rect.height as f32 / 2.0)
    }

    pub fn panel(rect: RectInt) -> Self {
        Self::from_rect(rect, style_tokens::RADIUS_ISLAND as f32)
    }

    pub fn lerp(self, to: Self, t: f32) -> Self {
        let mix = |a: f32, b: f32| a + (b - a) * t;
        Self {
            x: mix(self.x, to.x),
            y: mix(self.y, to.y),
            width: mix(self.width, to.width),
            height: mix(self.height, to.height),
            radius: mix(self.radius, to.radius),
        }
    }
}

struct Anim {
    from: Frame,
    to: Frame,
    morph: Morph,
    start_us: Option<i64>,
    on_settled: Option<Box<dyn FnOnce()>>,
}

mod imp {
    use super::*;

    pub struct IslandOutline {
        pub(super) child: RefCell<Option<gtk4::Widget>>,
        pub(super) current: Cell<Frame>,
        pub(super) layout_frame: Cell<Frame>,
        pub(super) anim: RefCell<Option<Anim>>,
        pub(super) tick_id: RefCell<Option<gtk4::TickCallbackId>>,
        pub(super) flat_top: Cell<bool>,
    }

    impl Default for IslandOutline {
        fn default() -> Self {
            let initial = Frame {
                x: 0.0,
                y: 0.0,
                width: 96.0,
                height: 24.0,
                radius: 12.0,
            };
            Self {
                child: RefCell::new(None),
                current: Cell::new(initial),
                layout_frame: Cell::new(initial),
                anim: RefCell::new(None),
                tick_id: RefCell::new(None),
                flat_top: Cell::new(false),
            }
        }
    }

    #[glib::object_subclass]
    impl ObjectSubclass for IslandOutline {
        const NAME: &'static str = "IslandcastOutline";
        type Type = super::IslandOutline;
        type ParentType = gtk4::Widget;
    }

    impl ObjectImpl for IslandOutline {
        fn dispose(&self) {
            if let Some(id) = self.tick_id.borrow_mut().take() {
                id.remove();
            }
            self.anim.borrow_mut().take();
            if let Some(child) = self.child.borrow_mut().take() {
                child.unparent();
            }
        }
    }

    impl WidgetImpl for IslandOutline {
        fn measure(&self, orientation: gtk4::Orientation, _for_size: i32) -> (i32, i32, i32, i32) {
            match orientation {
                gtk4::Orientation::Horizontal => (ENVELOPE_W, ENVELOPE_W, -1, -1),
                gtk4::Orientation::Vertical => (ENVELOPE_H, ENVELOPE_H, -1, -1),
                _ => (0, 0, -1, -1),
            }
        }

        fn size_allocate(&self, _width: i32, _height: i32, baseline: i32) {
            if let Some(child) = self.child.borrow().as_ref() {
                let rect = self.layout_frame.get();
                let alloc = gtk4::Allocation::new(
                    rect.x.round() as i32,
                    rect.y.round() as i32,
                    rect.width.round().max(1.0) as i32,
                    rect.height.round().max(1.0) as i32,
                );
                child.size_allocate(&alloc, baseline);
            }
        }

        fn snapshot(&self, snapshot: &gtk4::Snapshot) {
            // Keep the render tree non-empty so GTK still runs the Wayland frame commit and
            // flushes wl_surface.set_input_region when the child is hidden (e.g. TopNotch Bare).
            snapshot.append_color(
                &gdk::RGBA::TRANSPARENT,
                &graphene::Rect::new(0.0, 0.0, 1.0, 1.0),
            );
            let Some(child) = self.child.borrow().clone() else {
                return;
            };
            let frame = self.current.get();
            if frame.width <= 0.0 || frame.height <= 0.0 {
                return;
            }
            if self.anim.borrow().is_some() {
                let bounds = graphene::Rect::new(frame.x, frame.y, frame.width, frame.height);
                let max_r = (frame.width.min(frame.height) / 2.0).max(0.0);
                let r = frame.radius.min(max_r);
                let rounded = if self.flat_top.get() {
                    let corner = graphene::Size::new(r, r);
                    let zero = graphene::Size::zero();
                    gsk::RoundedRect::new(bounds, zero, zero, corner, corner)
                } else {
                    gsk::RoundedRect::from_rect(bounds, r)
                };
                snapshot.push_rounded_clip(&rounded);
                self.obj().snapshot_child(&child, snapshot);
                snapshot.pop();
            } else {
                // Settled: let the child's own border-radius and lift box-shadow draw into BLEED.
                self.obj().snapshot_child(&child, snapshot);
            }
        }
    }
}

glib::wrapper! {
    pub struct IslandOutline(ObjectSubclass<imp::IslandOutline>)
        @extends gtk4::Widget,
        @implements gtk4::Accessible, gtk4::Buildable, gtk4::ConstraintTarget;
}

impl IslandOutline {
    pub fn new() -> Self {
        let obj: Self = glib::Object::new();
        obj.set_hexpand(false);
        obj.set_vexpand(false);
        obj
    }

    pub fn set_child(&self, widget: Option<&impl IsA<gtk4::Widget>>) {
        let imp = self.imp();
        if let Some(old) = imp.child.borrow_mut().take() {
            old.remove_css_class("morphing");
            old.unparent();
        }
        if let Some(w) = widget {
            let w = w.as_ref().clone();
            w.set_parent(self);
            set_class(&w, TOP_NOTCH_CLASS, imp.flat_top.get());
            if imp.tick_id.borrow().is_some() {
                w.add_css_class("morphing");
            }
            *imp.child.borrow_mut() = Some(w);
        }
        self.queue_allocate();
        self.queue_draw();
    }

    /// Docks the outline at the top edge: square top corners while morphing and `.top-notch` on
    /// every child so pages keep clear of the notch strip.
    pub fn set_flat_top(&self, flat: bool) {
        let imp = self.imp();
        imp.flat_top.set(flat);
        if let Some(child) = imp.child.borrow().as_ref() {
            set_class(child, TOP_NOTCH_CLASS, flat);
        }
        self.queue_draw();
    }

    pub fn current_frame(&self) -> Frame {
        self.imp().current.get()
    }

    pub fn is_animating(&self) -> bool {
        self.imp().tick_id.borrow().is_some()
    }

    pub fn snap(&self, frame: Frame) {
        let imp = self.imp();
        if let Some(id) = imp.tick_id.borrow_mut().take() {
            id.remove();
        }
        imp.anim.borrow_mut().take();
        self.set_morphing_class(false);
        imp.current.set(frame);
        imp.layout_frame.set(frame);
        self.queue_allocate();
        self.queue_draw();
    }

    /// Starts a spring morph from the current interpolated frame to `to`.
    /// When `layout` is `Some`, content keeps that layout while the outline clips it.
    pub fn start(
        &self,
        to: Frame,
        layout: Option<Frame>,
        morph: Morph,
        animate: bool,
        on_settled: impl FnOnce() + 'static,
    ) {
        let imp = self.imp();
        let animations_allowed = animate
            && gtk4::Settings::default().is_none_or(|settings| settings.is_gtk_enable_animations());
        if !animations_allowed {
            self.snap(to);
            on_settled();
            return;
        }
        let from = imp.current.get();
        if let Some(layout_frame) = layout {
            imp.layout_frame.set(layout_frame);
            self.queue_allocate();
        }
        self.set_morphing_class(true);
        *imp.anim.borrow_mut() = Some(Anim {
            from,
            to,
            morph,
            start_us: None,
            on_settled: Some(Box::new(on_settled)),
        });

        if imp.tick_id.borrow().is_none() {
            let id = self.add_tick_callback(|outline, clock| outline.on_tick(clock));
            *imp.tick_id.borrow_mut() = Some(id);
        }
    }

    fn set_morphing_class(&self, active: bool) {
        if active {
            self.add_css_class("morphing");
            if let Some(child) = self.imp().child.borrow().as_ref() {
                child.add_css_class("morphing");
            }
        } else {
            self.remove_css_class("morphing");
            if let Some(child) = self.imp().child.borrow().as_ref() {
                child.remove_css_class("morphing");
            }
        }
    }

    fn on_tick(&self, clock: &gtk4::gdk::FrameClock) -> glib::ControlFlow {
        let imp = self.imp();
        let now_us = clock.frame_time();
        let finished = {
            let mut anim_ref = imp.anim.borrow_mut();
            let Some(anim) = anim_ref.as_mut() else {
                drop(anim_ref);
                imp.tick_id.borrow_mut().take();
                self.set_morphing_class(false);
                return glib::ControlFlow::Break;
            };
            let start = *anim.start_us.get_or_insert(now_us);
            let elapsed = now_us.saturating_sub(start);
            let progress = anim.morph.progress(elapsed) as f32;
            if progress >= 1.0 {
                imp.current.set(anim.to);
                let settled = anim.on_settled.take();
                let to = anim.to;
                *anim_ref = None;
                Some((to, settled))
            } else {
                imp.current.set(anim.from.lerp(anim.to, progress));
                None
            }
        };

        self.queue_draw();

        if let Some((to, settled)) = finished {
            imp.tick_id.borrow_mut().take();
            imp.layout_frame.set(to);
            self.set_morphing_class(false);
            self.queue_allocate();
            self.queue_draw();
            if let Some(cb) = settled {
                cb();
            }
            glib::ControlFlow::Break
        } else {
            glib::ControlFlow::Continue
        }
    }
}

impl Default for IslandOutline {
    fn default() -> Self {
        Self::new()
    }
}

const TOP_NOTCH_CLASS: &str = "top-notch";

fn set_class(widget: &gtk4::Widget, class: &str, on: bool) {
    if on {
        widget.add_css_class(class);
    } else {
        widget.remove_css_class(class);
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::rc::Rc;

    use super::*;
    use crate::island::region::LayoutMode;
    use crate::island::surface::SurfaceMode;
    use crate::pages::pill::{build_pill_for_activity, pill_rect_for_activity};
    use crate::pages::test_support::{host, pump_until};
    use crate::style::Finish;
    use islandcast_core::island::Appearance;

    fn snapshot_outline(win: &gtk4::Window, outline: &IslandOutline) -> Option<gsk::RenderNode> {
        let snap = gtk4::Snapshot::new();
        win.snapshot_child(outline, &snap);
        snap.to_node()
    }

    fn wait_paint(win: &gtk4::Window) {
        let clock = win.surface().expect("window surface").frame_clock();
        let painted = Rc::new(Cell::new(false));
        let flag = painted.clone();
        let handler = clock.connect_after_paint(move |_| flag.set(true));
        win.queue_draw();
        assert!(pump_until(|| painted.get()));
        clock.disconnect(handler);
    }

    #[gtk4::test]
    fn hidden_or_empty_outline_still_emits_render_node() {
        let outline = IslandOutline::new();
        let win = host(&outline, ENVELOPE_W, ENVELOPE_H);

        assert!(
            snapshot_outline(&win, &outline).is_some(),
            "outline with no child omitted a render node"
        );

        let pill = build_pill_for_activity(
            None,
            Finish::Graphite,
            SurfaceMode::Solid,
            false,
            Some(180),
            None,
        );
        assert!(!pill.is_visible());
        let pill_rect = pill_rect_for_activity(
            Appearance::linux_default(),
            LayoutMode::TopNotch { notch_width: 180 },
            None,
        );
        outline.set_child(Some(&pill));
        outline.snap(Frame::pill(pill_rect));
        wait_paint(&win);
        assert!(
            snapshot_outline(&win, &outline).is_some(),
            "hidden top-notch pill omitted a render node"
        );

        outline.snap(Frame::from_rect(
            RectInt {
                x: 0,
                y: 0,
                width: 0,
                height: 0,
            },
            0.0,
        ));
        wait_paint(&win);
        assert!(
            snapshot_outline(&win, &outline).is_some(),
            "zero-sized frame omitted a render node"
        );

        win.destroy();
    }
}
