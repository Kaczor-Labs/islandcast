// Ported to Rust on 2026-12-01 from Tinycast (AGPL-3.0-or-later).
// Tinycast/Features/WindowManagement/Model/WindowPlacementEngine.swift @ 9d19a6e507efb49ab1796a47711ecf0f8acae6dc
// Tests/WindowCommandTests.swift @ 9d19a6e507efb49ab1796a47711ecf0f8acae6dc

use crate::Rect;

use super::{Anchor, BuiltIn, Screen, Settings, SizeSpec, host_screen};

#[derive(Clone, Copy, Debug)]
pub(super) enum PlacementKind {
    BuiltIn(BuiltIn),
    Custom(SizeSpec),
}

pub(super) struct Placement {
    pub frame: Rect,
    pub resizes: bool,
    pub tile: Option<BuiltIn>,
    canvas: Rect,
    anchor: Anchor,
}

impl Placement {
    pub(super) fn constrained(&self, width: f64, height: f64) -> Rect {
        let rect = anchored(self.frame, width, height, self.anchor);
        clamped(rect, self.canvas)
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub(super) struct History {
    pub restore: Option<Rect>,
    pub tile: Option<BuiltIn>,
}

pub(super) fn place(
    action: PlacementKind,
    current: Rect,
    screens: &[Screen],
    gap: f64,
    settings: Settings,
    history: History,
) -> Option<Placement> {
    let host = host_screen(current, screens)?;
    let requested_gap = gap;
    let (canvas, gap) = work_area(host.visible, requested_gap)?;
    let mut resizes = true;
    let mut applied_tile = None;
    let (frame, canvas, anchor) = match action {
        PlacementKind::Custom(spec) => {
            let mut frame = anchored(
                canvas,
                spec.width.length(canvas.width),
                spec.height.length(canvas.height),
                spec.anchor,
            );
            frame.x += f64::from(spec.offset.x);
            frame.y += f64::from(spec.offset.y);
            (clamped(frame, canvas), canvas, spec.anchor)
        }
        PlacementKind::BuiltIn(command) => {
            use BuiltIn::*;

            let visible = host.visible;
            let portrait = host.frame.height > host.frame.width;
            if let Some((frame, anchor)) = tile(command, visible, gap, portrait) {
                applied_tile = Some(command);
                (frame, canvas, anchor)
            } else {
                match command {
                    Maximize => {
                        return Some(Placement {
                            frame: canvas,
                            canvas,
                            anchor: Anchor::TopLeft,
                            resizes,
                            tile: None,
                        });
                    }
                    Center => (centred(current, canvas), canvas, Anchor::Center),
                    AlmostMaximize | ReasonableSize => {
                        let (width, height) = if command == AlmostMaximize {
                            (canvas.width * 0.9, canvas.height * 0.9)
                        } else {
                            (
                                (canvas.width * 0.6).min(1025.0),
                                (canvas.height * 0.6).min(900.0),
                            )
                        };
                        (
                            anchored(canvas, width, height, Anchor::Center),
                            canvas,
                            Anchor::Center,
                        )
                    }
                    MaximizeHeight => (
                        clamped(
                            Rect {
                                y: canvas.y,
                                height: canvas.height,
                                ..current
                            },
                            canvas,
                        ),
                        canvas,
                        Anchor::TopLeft,
                    ),
                    MaximizeWidth => (
                        clamped(
                            Rect {
                                x: canvas.x,
                                width: canvas.width,
                                ..current
                            },
                            canvas,
                        ),
                        canvas,
                        Anchor::TopLeft,
                    ),
                    MakeLarger | MakeSmaller => (
                        resized(current, canvas, command == MakeLarger),
                        canvas,
                        Anchor::Center,
                    ),
                    MoveLeft | MoveRight | MoveUp | MoveDown | MoveToLeftEdge | MoveToRightEdge
                    | MoveToTopEdge | MoveToBottomEdge => {
                        resizes = false;
                        (shifted(current, canvas, command)?, canvas, Anchor::TopLeft)
                    }
                    NextDisplay | PreviousDisplay => {
                        let destination =
                            adjacent_display(command, host, screens, settings.wraps_displays)?;
                        let (target, target_gap) = work_area(destination.visible, requested_gap)?;
                        applied_tile = history.tile.filter(|_| settings.keeps_proportions);
                        let frame = applied_tile
                            .and_then(|tile_command| {
                                tile(
                                    tile_command,
                                    destination.visible,
                                    target_gap,
                                    destination.frame.height > destination.frame.width,
                                )
                                .map(|(frame, _)| frame)
                            })
                            .unwrap_or_else(|| {
                                moved_to_display(
                                    current,
                                    canvas,
                                    target,
                                    destination.visible,
                                    settings.keeps_proportions,
                                )
                            });
                        (frame, target, Anchor::Center)
                    }
                    Restore => {
                        let original = history.restore?;
                        let host = host_screen(original, screens)?;
                        let (canvas, _) = work_area(host.visible, gap)?;
                        let visible = host.visible;
                        let overlap_width = (original.x + original.width)
                            .min(visible.x + visible.width)
                            - original.x.max(visible.x);
                        let overlap_height = (original.y + original.height)
                            .min(visible.y + visible.height)
                            - original.y.max(visible.y);
                        let frame = if overlap_width < 40.0 || overlap_height < 40.0 {
                            rounded(clamped(
                                anchored(visible, original.width, original.height, Anchor::Center),
                                visible,
                            ))
                        } else {
                            original
                        };
                        return Some(Placement {
                            frame,
                            canvas,
                            anchor: Anchor::Center,
                            resizes,
                            tile: None,
                        });
                    }
                    _ => return None,
                }
            }
        }
    };
    let frame = rounded(frame);
    has_area(frame).then_some(Placement {
        frame,
        canvas,
        anchor,
        resizes,
        tile: applied_tile,
    })
}

fn work_area(visible: Rect, gap: f64) -> Option<(Rect, f64)> {
    if !has_area(visible) {
        return None;
    }
    let gap = if gap.is_finite() { gap.max(0.0) } else { 0.0 };
    let gap = gap.min(visible.width.min(visible.height) * 0.1);
    Some((
        Rect {
            x: visible.x + gap,
            y: visible.y + gap,
            width: visible.width - 2.0 * gap,
            height: visible.height - 2.0 * gap,
        },
        gap,
    ))
}

fn centred(current: Rect, canvas: Rect) -> Rect {
    anchored(
        canvas,
        current.width.min(canvas.width),
        current.height.min(canvas.height),
        Anchor::Center,
    )
}

fn resized(current: Rect, canvas: Rect, larger: bool) -> Rect {
    let factor = if larger { 1.0 } else { -1.0 };
    let axis = |value: f64, length: f64, minimum: f64| {
        let step = ((length * 0.025).round() * 2.0).max(2.0);
        let floor = length.min(minimum.max(length * 0.15));
        (value + step * factor).clamp(floor, length)
    };
    let width = axis(current.width, canvas.width, 200.0);
    let height = axis(current.height, canvas.height, 150.0);
    clamped(anchored(current, width, height, Anchor::Center), canvas)
}

fn shifted(mut frame: Rect, canvas: Rect, command: BuiltIn) -> Option<Rect> {
    use BuiltIn::*;
    if !has_area(frame) {
        return None;
    }
    let dx = (canvas.width * 0.05).round();
    let dy = (canvas.height * 0.05).round();
    match command {
        MoveLeft => frame.x -= dx,
        MoveRight => frame.x += dx,
        MoveUp => frame.y -= dy,
        MoveDown => frame.y += dy,
        MoveToLeftEdge => frame.x = canvas.x,
        MoveToRightEdge => frame.x = canvas.x + canvas.width - frame.width,
        MoveToTopEdge => frame.y = canvas.y,
        MoveToBottomEdge => frame.y = canvas.y + canvas.height - frame.height,
        _ => return None,
    }
    Some(clamped(frame, canvas))
}

fn adjacent_display<'a>(
    command: BuiltIn,
    host: &Screen,
    screens: &'a [Screen],
    wraps: bool,
) -> Option<&'a Screen> {
    if screens.len() < 2 {
        return None;
    }
    let mut ordered: Vec<_> = screens.iter().collect();
    ordered.sort_by(|first, second| {
        first
            .frame
            .x
            .total_cmp(&second.frame.x)
            .then(first.frame.y.total_cmp(&second.frame.y))
    });
    let index = ordered
        .iter()
        .position(|&screen| std::ptr::eq(screen, host))?;
    match command {
        BuiltIn::NextDisplay => ordered
            .get(index + 1)
            .or_else(|| wraps.then(|| &ordered[0])),
        BuiltIn::PreviousDisplay => index
            .checked_sub(1)
            .and_then(|index| ordered.get(index))
            .or_else(|| wraps.then(|| &ordered[ordered.len() - 1])),
        _ => None,
    }
    .copied()
}

fn moved_to_display(frame: Rect, source: Rect, target: Rect, visible: Rect, scales: bool) -> Rect {
    let (scale_x, scale_y) = if scales {
        (target.width / source.width, target.height / source.height)
    } else {
        (1.0, 1.0)
    };
    clamped(
        Rect {
            x: target.x + (frame.x - source.x) * scale_x,
            y: target.y + (frame.y - source.y) * scale_y,
            width: (frame.width * scale_x).min(visible.width),
            height: (frame.height * scale_y).min(visible.height),
        },
        visible,
    )
}

fn has_area(rect: Rect) -> bool {
    rect.x.is_finite()
        && rect.y.is_finite()
        && rect.width.is_finite()
        && rect.height.is_finite()
        && rect.width > 0.0
        && rect.height > 0.0
}

fn tile(command: BuiltIn, visible: Rect, gap: f64, portrait: bool) -> Option<(Rect, Anchor)> {
    use BuiltIn::*;

    const THIRD: f64 = 1.0 / 3.0;
    let full = (0.0, 1.0);
    let first = (0.0, 0.5);
    let last = (0.5, 1.0);
    let (x, y, anchor) = match command {
        LeftHalf => (first, full, Anchor::TopLeft),
        RightHalf => (last, full, Anchor::TopRight),
        TopHalf => (full, first, Anchor::TopLeft),
        BottomHalf => (full, last, Anchor::BottomLeft),
        TopLeftQuarter => (first, first, Anchor::TopLeft),
        TopRightQuarter => (last, first, Anchor::TopRight),
        BottomLeftQuarter => (first, last, Anchor::BottomLeft),
        BottomRightQuarter => (last, last, Anchor::BottomRight),
        relative => {
            let (span, anchor) = match relative {
                FirstThreeFourths => ((0.0, 0.75), Anchor::TopLeft),
                LastThreeFourths => ((0.25, 1.0), Anchor::TopRight),
                FirstThird => ((0.0, THIRD), Anchor::TopLeft),
                CenterThird => ((THIRD, 2.0 * THIRD), Anchor::Top),
                LastThird => ((2.0 * THIRD, 1.0), Anchor::TopRight),
                FirstTwoThirds => ((0.0, 2.0 * THIRD), Anchor::TopLeft),
                LastTwoThirds => ((THIRD, 1.0), Anchor::TopRight),
                CenterHalf => ((0.25, 0.75), Anchor::Top),
                CenterTwoThirds => ((THIRD / 2.0, 1.0 - THIRD / 2.0), Anchor::Top),
                _ => return None,
            };
            if portrait {
                let anchor = match anchor {
                    Anchor::Top => Anchor::Left,
                    Anchor::TopRight => Anchor::BottomLeft,
                    other => other,
                };
                (full, span, anchor)
            } else {
                (span, full, anchor)
            }
        }
    };

    let (x, width) = tile_axis(x, visible.x, visible.width, gap);
    let (y, height) = tile_axis(y, visible.y, visible.height, gap);
    Some((
        Rect {
            x,
            y,
            width,
            height,
        },
        anchor,
    ))
}

fn tile_axis((start, end): (f64, f64), origin: f64, length: f64, gap: f64) -> (f64, f64) {
    let first = origin + start * length + if start == 0.0 { gap } else { gap / 2.0 };
    let last = origin + end * length - if end == 1.0 { gap } else { gap / 2.0 };
    (first, (last - first).max(1.0))
}

fn anchored(bounds: Rect, width: f64, height: f64, anchor: Anchor) -> Rect {
    let (x, y) = anchor.fractions();
    Rect {
        x: bounds.x + (bounds.width - width) * x,
        y: bounds.y + (bounds.height - height) * y,
        width,
        height,
    }
}

fn clamped(rect: Rect, canvas: Rect) -> Rect {
    let x = rect
        .x
        .clamp(canvas.x, canvas.x + (canvas.width - rect.width).max(0.0));
    let y = rect
        .y
        .clamp(canvas.y, canvas.y + (canvas.height - rect.height).max(0.0));
    Rect { x, y, ..rect }
}

pub(super) fn rounded(rect: Rect) -> Rect {
    let x = rect.x.round();
    let y = rect.y.round();
    Rect {
        x,
        y,
        width: (rect.x + rect.width).round() - x,
        height: (rect.y + rect.height).round() - y,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with_gap(
        action: PlacementKind,
        current: Rect,
        screens: &[Screen],
        gap: f64,
    ) -> Option<Placement> {
        place(
            action,
            current,
            screens,
            gap,
            Settings::default(),
            History::default(),
        )
    }

    fn rect(x: f64, y: f64, width: f64, height: f64) -> Rect {
        Rect {
            x,
            y,
            width,
            height,
        }
    }

    #[test]
    fn tiles_share_one_gap_and_transpose_only_relative_directions() {
        let visible = rect(-900.0, 20.0, 900.0, 580.0);
        let current = rect(-500.0, 50.0, 400.0, 300.0);
        let landscape = [Screen {
            frame: rect(-900.0, 0.0, 900.0, 600.0),
            visible,
        }];
        let on_landscape = |command| {
            with_gap(PlacementKind::BuiltIn(command), current, &landscape, 8.0)
                .unwrap()
                .frame
        };
        assert_eq!(
            on_landscape(BuiltIn::FirstThird),
            rect(-892.0, 28.0, 288.0, 564.0)
        );
        assert_eq!(
            on_landscape(BuiltIn::CenterThird),
            rect(-596.0, 28.0, 292.0, 564.0)
        );
        assert_eq!(
            on_landscape(BuiltIn::LastThird),
            rect(-296.0, 28.0, 288.0, 564.0)
        );
        let portrait = [Screen {
            frame: rect(0.0, 0.0, 600.0, 900.0),
            visible: rect(0.0, 20.0, 600.0, 870.0),
        }];
        let on_portrait = |command| {
            with_gap(PlacementKind::BuiltIn(command), current, &portrait, 8.0)
                .unwrap()
                .frame
        };
        assert_eq!(
            on_portrait(BuiltIn::LastTwoThirds),
            rect(8.0, 314.0, 584.0, 568.0)
        );
        assert_eq!(
            on_portrait(BuiltIn::LeftHalf),
            rect(8.0, 28.0, 288.0, 854.0)
        );
        assert_eq!(
            on_portrait(BuiltIn::CenterHalf),
            rect(8.0, 242.0, 584.0, 427.0)
        );
    }

    #[test]
    fn maximize_keeps_the_fractional_canvas_and_tiles_round_its_edges() {
        let area = rect(-100.5, -50.5, 40.0, 20.0);
        let screens = [Screen {
            frame: area,
            visible: area,
        }];
        let maximize = |gap| {
            with_gap(
                PlacementKind::BuiltIn(BuiltIn::Maximize),
                area,
                &screens,
                gap,
            )
            .unwrap()
            .frame
        };
        assert_eq!(maximize(64.0), rect(-98.5, -48.5, 36.0, 16.0));
        assert_eq!(maximize(f64::INFINITY), area);
        assert_eq!(maximize(-1.0), maximize(0.0));
        let left_half = with_gap(
            PlacementKind::BuiltIn(BuiltIn::LeftHalf),
            area,
            &screens,
            64.0,
        )
        .unwrap();
        assert_eq!(left_half.frame, rect(-99.0, -49.0, 17.0, 16.0));

        let invalid = [Screen {
            frame: area,
            visible: rect(0.0, 0.0, 10.0, 0.0),
        }];
        assert!(
            with_gap(
                PlacementKind::BuiltIn(BuiltIn::Maximize),
                area,
                &invalid,
                0.0
            )
            .is_none()
        );
    }
}

#[cfg(test)]
mod display_moves {
    use super::*;
    use BuiltIn::*;

    fn rect(x: f64, y: f64, width: f64, height: f64) -> Rect {
        Rect {
            x,
            y,
            width,
            height,
        }
    }

    fn screen(frame: Rect) -> Screen {
        Screen {
            frame,
            visible: frame,
        }
    }

    #[test]
    fn quarters_keep_literal_axes_and_fourths_follow_the_long_side() {
        let portrait = [screen(rect(0.0, 0.0, 800.0, 1200.0))];
        let current = rect(30.0, 30.0, 400.0, 300.0);
        let frame = |command| {
            place(
                PlacementKind::BuiltIn(command),
                current,
                &portrait,
                8.0,
                Settings::default(),
                History::default(),
            )
            .unwrap()
            .frame
        };
        assert_eq!(frame(BottomRightQuarter), rect(404.0, 604.0, 388.0, 588.0));
        assert_eq!(frame(FirstThreeFourths), rect(8.0, 8.0, 784.0, 888.0));
    }

    #[test]
    fn next_display_retiles_on_portrait_and_can_keep_the_size_in_points() {
        let landscape = screen(rect(0.0, 0.0, 1440.0, 900.0));
        let portrait = screen(rect(1440.0, 0.0, 800.0, 1200.0));
        let screens = [portrait, landscape];
        let start = rect(0.0, 0.0, 480.0, 900.0);
        let history = History {
            tile: Some(FirstThird),
            ..Default::default()
        };
        let moved = place(
            PlacementKind::BuiltIn(NextDisplay),
            start,
            &screens,
            0.0,
            Settings::default(),
            history,
        )
        .unwrap();
        assert_eq!(moved.frame, rect(1440.0, 0.0, 800.0, 400.0));
        assert_eq!(moved.tile, Some(FirstThird));
        let keep_points = Settings {
            keeps_proportions: false,
            ..Default::default()
        };
        let moved = place(
            PlacementKind::BuiltIn(NextDisplay),
            start,
            &screens,
            0.0,
            keep_points,
            history,
        )
        .unwrap();
        assert_eq!(moved.frame, rect(1440.0, 0.0, 480.0, 900.0));
        assert_eq!(moved.tile, None);

        let no_wrap = Settings {
            wraps_displays: false,
            ..Default::default()
        };
        assert!(
            place(
                PlacementKind::BuiltIn(PreviousDisplay),
                start,
                &screens,
                0.0,
                no_wrap,
                history
            )
            .is_none()
        );
        assert!(
            place(
                PlacementKind::BuiltIn(NextDisplay),
                start,
                &screens[1..],
                0.0,
                Settings::default(),
                history
            )
            .is_none()
        );
    }

    #[test]
    fn sizing_steps_are_inverses_and_saturate_at_the_work_area() {
        let screens = [screen(rect(0.0, 0.0, 1440.0, 900.0))];
        let apply = |command, frame| {
            place(
                PlacementKind::BuiltIn(command),
                frame,
                &screens,
                12.0,
                Settings::default(),
                History::default(),
            )
            .unwrap()
            .frame
        };
        let initial = rect(100.0, 100.0, 600.0, 400.0);
        assert_eq!(apply(MakeSmaller, apply(MakeLarger, initial)), initial);
        assert_eq!(apply(MakeLarger, apply(MakeSmaller, initial)), initial);
        let filled = (0..40).fold(initial, |frame, _| apply(MakeLarger, frame));
        assert_eq!(filled, apply(Maximize, initial));
        let minimum = (0..40).fold(initial, |frame, _| apply(MakeSmaller, frame));
        assert_eq!(minimum, apply(MakeSmaller, minimum));
        assert!(minimum.width >= 200.0 && minimum.height >= 150.0);
    }
}
