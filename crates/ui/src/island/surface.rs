use gpui_kit::Div;
use gpui_kit::assets::IconName;
use gpui_kit::base::ElementExt as _;
use gpui_kit::base::motion::{Interpolate, Transition, transition};
use gpui_kit::component::{ActiveTheme, Icon, Sizable, h_flex, progress::Progress};
use gpui_kit::{
    AnyElement, App, Entity, IntoElement, Pixels, RenderOnce, SharedString, Size, TestSupportExt,
    Window, div, prelude::*, px, size,
};

use super::Pill;
use crate::theme::{
    ACTIVITY_HEIGHT, ACTIVITY_WIDTH, ISLAND_EDGE, ISLAND_EDGE_WIDTH, ISLAND_FILL, ISLAND_TOP_INSET,
    LAUNCHER_INITIAL_HEIGHT, LAUNCHER_WIDTH, PILL_FILL, PILL_HEIGHT, PILL_WIDTH,
};

/// Content shown inside the compact island.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Activity {
    /// The resting pill.
    #[default]
    Idle,
    /// A named level with a leading icon and percentage.
    Level {
        icon: IconName,
        label: SharedString,
        percent: u8,
    },
    /// A file transfer with its current percentage.
    Progress { file: SharedString, percent: u8 },
    /// A completed operation.
    Confirmation(SharedString),
}

impl Activity {
    fn frame(&self) -> Outline {
        match self {
            Self::Idle => {
                Outline::new(size(PILL_WIDTH, PILL_HEIGHT), PILL_HEIGHT / 2., PILL_FILL.a)
            }
            _ => Outline::new(
                size(ACTIVITY_WIDTH, ACTIVITY_HEIGHT),
                ACTIVITY_HEIGHT / 2.,
                ISLAND_FILL.a,
            ),
        }
    }
}

/// The activity content shared by the floating island and the settings preview.
#[must_use]
#[derive(Clone, Debug, IntoElement)]
pub struct ActivityView(Activity);

impl ActivityView {
    /// Use the same activity composition anywhere a compact preview is needed.
    pub fn new(activity: Activity) -> Self {
        Self(activity)
    }

    /// Give an inline preview the same dimensions and outline as the live capsule.
    #[must_use]
    pub fn preview(self) -> impl IntoElement {
        let frame = self.0.frame();
        div()
            .w(frame.size.width)
            .h(frame.size.height)
            .rounded(frame.radius)
            .bg(ISLAND_FILL)
            .border(ISLAND_EDGE_WIDTH)
            .border_color(ISLAND_EDGE)
            .child(self)
    }
}

impl RenderOnce for ActivityView {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let row = h_flex()
            .size_full()
            .gap_2()
            .px_3()
            .text_sm()
            .text_color(cx.theme().foreground);

        let (icon, label, percent) = match self.0 {
            Activity::Idle => return row,
            Activity::Level {
                icon,
                label,
                percent,
            } => (icon, label, Some(percent)),
            Activity::Progress { file, percent } => (IconName::Download, file, Some(percent)),
            Activity::Confirmation(label) => (IconName::Check, label, None),
        };
        row.when(percent.is_none(), Div::justify_center)
            .child(Icon::new(icon).small().flex_none())
            .child(
                div()
                    .min_w_0()
                    .when(percent.is_some(), Div::max_w_32)
                    .truncate()
                    .child(label.clone()),
            )
            .when_some(percent, |row, percent| {
                let percent = percent.min(100);
                row.child(
                    div().flex_1().min_w_12().child(
                        Progress::new("activity-meter")
                            .xsmall()
                            .accessibility_label(label)
                            .value(f32::from(percent)),
                    ),
                )
                .child(
                    div()
                        .flex_none()
                        .w_9()
                        .text_right()
                        .text_color(cx.theme().muted_foreground)
                        .child(format!("{percent}%")),
                )
            })
    }
}

/// The centered outline shared by the resting pill, live activity and launcher.
#[must_use]
#[derive(IntoElement)]
pub struct IslandSurface {
    pill: Entity<Pill>,
    activity: Activity,
    launcher: Option<AnyElement>,
}

impl IslandSurface {
    /// Compose the existing idle pill and the current activity.
    pub fn new(pill: Entity<Pill>, activity: Activity) -> Self {
        Self {
            pill,
            activity,
            launcher: None,
        }
    }

    /// Grow the island to fit the provided launcher.
    pub fn launcher(mut self, content: impl IntoElement) -> Self {
        self.launcher = Some(content.into_any_element());
        self
    }
}

impl RenderOnce for IslandSurface {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let viewport = window.viewport_size();
        let inset = cx.theme().spacing_tokens().sm;
        let width = LAUNCHER_WIDTH
            .min(viewport.width - inset * 2.)
            .max(PILL_WIDTH);
        let expanded = self.launcher.is_some();
        let height = expanded
            .then(|| window.use_keyed_state("launcher-height", cx, |_, _| LAUNCHER_INITIAL_HEIGHT));
        let live = !expanded && self.activity != Activity::Idle;
        let target = if let Some(height) = &height {
            Outline::new(
                size(width, *height.read(cx)),
                cx.theme().radius_2xl(),
                ISLAND_FILL.a,
            )
        } else {
            self.activity.frame()
        };
        let motion = cx.theme().motion_tokens();
        let frame = transition(
            "island-outline",
            target,
            Transition::new(motion.duration_normal).easing(motion.easing_move.clone()),
            window,
            cx,
        );
        let at_rest = !expanded && !live && frame == target;

        div()
            .id("island")
            .w_full()
            .pt(ISLAND_TOP_INSET)
            .flex()
            .justify_center()
            .child(
                div()
                    .id("island-outline")
                    .test_support()
                    .relative()
                    .w(frame.size.width)
                    .h(frame.size.height)
                    .overflow_hidden()
                    .when(at_rest, |shape| shape.child(self.pill))
                    .when(!at_rest, |shape| {
                        shape
                            .rounded(frame.radius)
                            .bg(ISLAND_FILL.alpha(frame.opacity))
                            .border(ISLAND_EDGE_WIDTH)
                            .border_color(ISLAND_EDGE)
                    })
                    .when_some(self.launcher.zip(height), |shape, (launcher, height)| {
                        shape.child(
                            div()
                                .id("island-launcher-content")
                                .absolute()
                                .top_0()
                                .left((frame.size.width - width) / 2.)
                                .w(width)
                                .px(inset)
                                .py_1()
                                .on_prepaint(move |bounds, window, cx| {
                                    let measured = bounds.size.height + ISLAND_EDGE_WIDTH * 2.;
                                    if measured != *height.read(cx) {
                                        height.update(cx, |height, _| *height = measured);
                                        window.request_animation_frame();
                                    }
                                })
                                .child(launcher),
                        )
                    })
                    .when(live, |shape| {
                        shape.child(
                            div()
                                .absolute()
                                .top_0()
                                .left((frame.size.width - ACTIVITY_WIDTH) / 2.)
                                .w(ACTIVITY_WIDTH)
                                .h_full()
                                .child(ActivityView::new(self.activity)),
                        )
                    }),
            )
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Outline {
    size: Size<Pixels>,
    radius: Pixels,
    opacity: f32,
}

impl Outline {
    fn new(size: Size<Pixels>, radius: Pixels, opacity: f32) -> Self {
        Self {
            size,
            radius: radius.min(size.height / 2.).max(px(0.)),
            opacity,
        }
    }
}

impl Interpolate for Outline {
    fn interpolate(&self, target: &Self, progress: f32) -> Self {
        Self::new(
            self.size.interpolate(&target.size, progress),
            self.radius.interpolate(&target.radius, progress),
            self.opacity.interpolate(&target.opacity, progress),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn morph_changes_width_height_and_radius_together() {
        let pill = Activity::Idle.frame();
        let panel = Outline::new(size(LAUNCHER_WIDTH, px(300.)), px(25.), 1.);
        let middle = pill.interpolate(&panel, 0.5);
        assert!(middle.size.width > pill.size.width && middle.size.width < panel.size.width);
        assert!(middle.size.height > pill.size.height && middle.size.height < panel.size.height);
        assert!(middle.radius > pill.radius && middle.radius < panel.radius);
        assert_eq!(
            middle,
            panel.interpolate(&pill, 0.5),
            "the same outline closes in reverse"
        );
    }
}
