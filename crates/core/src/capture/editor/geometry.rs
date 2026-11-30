// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Vorssaint
// Ported from Vorssaint Utils, Sources/Vorssaint/Services/QuickTools/ScreenshotSupport.swift
// and ScreenshotEditorController.swift (89d2626).

use crate::Rect;

use super::{HitMode, Mark, Shape};
use crate::capture::Point;
use crate::capture::image::{between, bottom, contains, right};

#[derive(Clone, Copy, Debug)]
pub(super) struct Grip {
    horizontal: i8,
    vertical: i8,
}

impl Grip {
    const ALL: [(i8, i8); 8] = [
        (-1, -1),
        (0, -1),
        (1, -1),
        (1, 0),
        (1, 1),
        (0, 1),
        (-1, 1),
        (-1, 0),
    ];

    pub(super) fn of(mark: &Mark, point: Point, scale: f64) -> Option<Self> {
        const MARK_REACH: f64 = 12.0;
        let tolerance = MARK_REACH * scale;
        if let Shape::Arrow([tail, tip]) = mark.shape {
            if distance(point, tail) < tolerance {
                return Some(Self {
                    horizontal: -1,
                    vertical: -1,
                });
            }
            if distance(point, tip) < tolerance {
                return Some(Self {
                    horizontal: 1,
                    vertical: 1,
                });
            }
        } else if !matches!(mark.shape, Shape::Text { .. }) {
            return Self::at(mark.bounds()?, point, tolerance);
        }
        None
    }

    fn at(rect: Rect, point: Point, tolerance: f64) -> Option<Self> {
        Self::ALL.into_iter().find_map(|(horizontal, vertical)| {
            let x = rect.x + rect.width * f64::from(horizontal + 1) / 2.0;
            let y = rect.y + rect.height * f64::from(vertical + 1) / 2.0;
            ((point.x - x).abs() <= tolerance && (point.y - y).abs() <= tolerance).then_some(Self {
                horizontal,
                vertical,
            })
        })
    }

    fn resize(self, origin: Rect, point: Point) -> Rect {
        between(
            Point {
                x: if self.horizontal < 0 {
                    point.x
                } else {
                    origin.x
                },
                y: if self.vertical < 0 { point.y } else { origin.y },
            },
            Point {
                x: if self.horizontal > 0 {
                    point.x
                } else {
                    right(origin)
                },
                y: if self.vertical > 0 {
                    point.y
                } else {
                    bottom(origin)
                },
            },
        )
    }
}

#[derive(Debug)]
pub(super) enum Crop {
    Resize(Rect, Grip),
    Move(Rect),
    Draw(Rect),
}

#[derive(Debug)]
pub(super) enum Drag {
    Idle,
    Select,
    Text,
    Draw {
        start: Point,
        id: u64,
    },
    Move {
        start: Point,
        mark: Mark,
        grip: Option<Grip>,
        recorded: bool,
    },
    Crop {
        start: Point,
        operation: Crop,
    },
}

impl Drag {
    pub(super) fn crop(start: Point, draft: Rect, bounds: Rect, scale: f64) -> Self {
        const CROP_REACH: f64 = 14.0;
        let operation = if let Some(grip) = Grip::at(draft, start, CROP_REACH * scale) {
            Crop::Resize(draft, grip)
        } else if contains(bounds, start) && (draft == bounds || !contains(draft, start)) {
            Crop::Draw(draft)
        } else if contains(draft, start) {
            Crop::Move(draft)
        } else {
            return Self::Idle;
        };
        Self::Crop { start, operation }
    }

    pub(super) fn crop_to(&self, point: Point, bounds: Rect) -> Option<Rect> {
        let Self::Crop { start, operation } = self else {
            return None;
        };
        let rect = match *operation {
            Crop::Resize(rect, grip) => grip.resize(rect, point),
            Crop::Draw(_) => between(*start, point),
            Crop::Move(rect) => Rect {
                x: (rect.x + point.x - start.x).clamp(0.0, (bounds.width - rect.width).max(0.0)),
                y: (rect.y + point.y - start.y).clamp(0.0, (bounds.height - rect.height).max(0.0)),
                ..rect
            },
        };
        Some(snap(rect, bounds))
    }
}

pub(super) fn reshape(mark: &Mark, start: Point, grip: Option<Grip>, point: Point) -> Mark {
    let mut updated = mark.clone();
    if let Some(grip) = grip {
        if let Shape::Arrow(points) = &mut updated.shape {
            points[usize::from(grip.horizontal > 0)] = point;
        } else if let Some(rect) = updated.bounds() {
            updated.set_bounds(grip.resize(rect, point));
        }
    } else {
        updated.offset(point.x - start.x, point.y - start.y);
    }
    updated
}

pub(super) fn snap(rect: Rect, bounds: Rect) -> Rect {
    let x = rect.x.round().clamp(0.0, bounds.width);
    let y = rect.y.round().clamp(0.0, bounds.height);
    Rect {
        x,
        y,
        width: right(rect).round().clamp(x, bounds.width) - x,
        height: bottom(rect).round().clamp(y, bounds.height) - y,
    }
}

fn distance(a: Point, b: Point) -> f64 {
    (a.x - b.x).hypot(a.y - b.y)
}

fn segment_distance(point: Point, start: Point, end: Point) -> f64 {
    let dx = end.x - start.x;
    let dy = end.y - start.y;
    let length_squared = dx * dx + dy * dy;
    if length_squared == 0.0 {
        return distance(point, start);
    }
    let fraction =
        (((point.x - start.x) * dx + (point.y - start.y) * dy) / length_squared).clamp(0.0, 1.0);
    distance(
        point,
        Point {
            x: start.x + fraction * dx,
            y: start.y + fraction * dy,
        },
    )
}

pub(super) fn hit(mark: &Mark, point: Point, scale: f64, mode: HitMode) -> bool {
    const HIT_TOLERANCE: f64 = 10.0;
    let tolerance = scale * HIT_TOLERANCE;
    if let Shape::Arrow([start, end]) = mark.shape {
        return segment_distance(point, start, end)
            <= tolerance + scale * mark.style.stroke.points() / 2.0;
    }
    let Some(rect) = mark.bounds() else {
        return false;
    };
    let expand = |margin: f64| Rect {
        x: rect.x - margin,
        y: rect.y - margin,
        width: rect.width + 2.0 * margin,
        height: rect.height + 2.0 * margin,
    };
    contains(expand(tolerance / 2.0), point)
        && (matches!(mode, HitMode::Interior)
            || matches!(mark.shape, Shape::Text { .. })
            || !contains(expand(-tolerance), point))
}
