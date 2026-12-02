// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Vorssaint
// Ported from Vorssaint Utils, Sources/Vorssaint/Services/QuickTools/ScreenshotEditorController.swift
// and ScreenshotSupport.swift (89d2626 and faada18d), and ScreenshotService.swift (89d2626).

//! Manual screenshot editor in full-resolution image pixels.

mod geometry;
mod keys;
mod render;

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use tempfile::TempDir;

use crate::Rect;

use super::image::{between, contains, valid_point};
use super::{Error, Image, Pixels, Point};
use geometry::{Drag, Grip, hit, snap};
pub use keys::{Key, KeyAction, KeyEvent, Modifiers, is_posted_copy};
pub use render::{Text, TextStyle};

const MIN_CROP_SIDE: f64 = 8.0;
const UNDO_LIMIT: usize = 60;

/// Editor tools in the order of the number shortcuts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tool {
    /// Select, move or reshape a mark.
    Select,
    /// Draw an arrow from tail to tip.
    #[default]
    Arrow,
    /// Replace pixels with a mosaic or soft blur.
    Blur,
    /// Crop the base image and its marks.
    Crop,
    /// Add or edit a text mark.
    Text,
    /// Draw an outlined rectangle.
    Rectangle,
    /// Draw a translucent, multiplied highlight.
    Highlighter,
    /// Draw an outlined ellipse.
    Ellipse,
}

impl Tool {
    /// Tools in rail and keyboard order.
    pub const ALL: [Self; 8] = [
        Self::Select,
        Self::Arrow,
        Self::Blur,
        Self::Crop,
        Self::Text,
        Self::Rectangle,
        Self::Highlighter,
        Self::Ellipse,
    ];

    /// Find a tool by its one-based number key.
    pub fn numbered(number: u32) -> Option<Self> {
        Self::ALL.get(number.checked_sub(1)? as usize).copied()
    }
}

/// The editor's fixed sRGB palette.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PaintColor {
    /// Standard red.
    #[default]
    Red,
    /// Orange.
    Orange,
    /// Yellow.
    Yellow,
    /// Green.
    Green,
    /// Blue.
    Blue,
    /// Purple.
    Purple,
    /// Near-black.
    Black,
    /// White.
    White,
}

impl PaintColor {
    /// Components shared by screen rendering and export.
    pub fn srgb(self) -> [f64; 3] {
        match self {
            Self::Red => [0.93, 0.26, 0.21],
            Self::Orange => [1.0, 0.58, 0.0],
            Self::Yellow => [1.0, 0.8, 0.0],
            Self::Green => [0.20, 0.78, 0.35],
            Self::Blue => [0.04, 0.52, 1.0],
            Self::Purple => [0.69, 0.32, 0.87],
            Self::Black => [0.09, 0.09, 0.11],
            Self::White => [1.0, 1.0, 1.0],
        }
    }
}

/// Preset widths for arrow and outline tools.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Stroke {
    /// Two points.
    Thin,
    /// Four points.
    #[default]
    Medium,
    /// Seven points.
    Thick,
}

impl Stroke {
    /// Width in captured points.
    pub fn points(self) -> f64 {
        match self {
            Self::Thin => 2.0,
            Self::Medium => 4.0,
            Self::Thick => 7.0,
        }
    }
}

/// Rendering style of a blur mark.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Blur {
    /// Replace the region with square samples.
    #[default]
    Pixelate,
    /// Gaussian-smoothed perturbed samples.
    Soft,
}

/// Style controls remembered by an open editor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Style {
    /// Palette selection.
    pub color: PaintColor,
    /// Arrow and outline width.
    pub stroke: Stroke,
    /// Text size in captured points.
    pub text_size: u32,
    /// Blur treatment.
    pub blur: Blur,
}

/// Text sizes offered by the editor.
pub const TEXT_SIZES: [u32; 12] = [10, 12, 14, 16, 19, 24, 28, 36, 48, 64, 72, 96];

impl Default for Style {
    fn default() -> Self {
        Self {
            color: PaintColor::Red,
            stroke: Stroke::Medium,
            text_size: 19,
            blur: Blur::Pixelate,
        }
    }
}

/// Shape data for one annotation, in image pixels.
#[derive(Clone, Debug, PartialEq)]
pub enum Shape {
    /// Arrow tail and tip.
    Arrow([Point; 2]),
    /// Outlined rectangle.
    Rectangle(Rect),
    /// Outlined ellipse.
    Ellipse(Rect),
    /// Multiply-blended rectangle.
    Highlighter(Rect),
    /// A redaction region.
    Blur(Rect),
    /// A single text line and its measured bounds.
    Text {
        /// Measured image-space bounds.
        bounds: Rect,
        /// Committed text.
        value: String,
    },
}

/// An annotation drawn above all earlier marks.
#[derive(Clone, Debug, PartialEq)]
pub struct Mark {
    id: u64,
    shape: Shape,
    style: Style,
}

impl Mark {
    /// Stable identifier within the editor.
    pub fn id(&self) -> u64 {
        self.id
    }

    /// The bounds or endpoints needed for handles and rendering.
    pub fn shape(&self) -> &Shape {
        &self.shape
    }

    /// The mark's own style.
    pub fn style(&self) -> Style {
        self.style
    }

    fn uses_stroke(&self) -> bool {
        matches!(
            self.shape,
            Shape::Arrow(_) | Shape::Rectangle(_) | Shape::Ellipse(_)
        )
    }

    fn bounds(&self) -> Option<Rect> {
        match self.shape {
            Shape::Arrow(_) => None,
            Shape::Rectangle(rect)
            | Shape::Ellipse(rect)
            | Shape::Highlighter(rect)
            | Shape::Blur(rect)
            | Shape::Text { bounds: rect, .. } => Some(rect),
        }
    }

    fn set_bounds(&mut self, bounds: Rect) {
        match &mut self.shape {
            Shape::Arrow(_) => {}
            Shape::Rectangle(rect)
            | Shape::Ellipse(rect)
            | Shape::Highlighter(rect)
            | Shape::Blur(rect)
            | Shape::Text { bounds: rect, .. } => *rect = bounds,
        }
    }

    fn offset(&mut self, dx: f64, dy: f64) {
        if let Shape::Arrow(points) = &mut self.shape {
            for point in points {
                point.x += dx;
                point.y += dy;
            }
        } else if let Some(rect) = self.bounds() {
            self.set_bounds(Rect {
                x: rect.x + dx,
                y: rect.y + dy,
                ..rect
            });
        }
    }
}

#[derive(Clone, Debug)]
struct Snapshot {
    crop: Pixels,
    marks: Vec<Mark>,
}

impl Snapshot {
    fn same(&self, other: &Self) -> bool {
        self.crop == other.crop && self.marks == other.marks
    }
}

#[derive(Debug)]
struct TextEdit {
    id: u64,
    value: String,
    bounds: Rect,
    is_new: bool,
}

/// A per-editor document, including the draft, selection, style and undo history.
#[derive(Debug)]
pub struct Editor {
    original: Image,
    state: Snapshot,
    clean: Snapshot,
    cropped: OnceLock<Image>,
    preview: Option<(Pixels, (u32, u32), render::Raster)>,
    tool: Tool,
    style: Style,
    selected: Option<u64>,
    text: Option<TextEdit>,
    crop_draft: Option<Rect>,
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
    drag: Option<Drag>,
    next_id: u64,
    seed: u64,
}

impl Editor {
    /// Open an original at its capture scale with the default tool and style.
    pub fn new(image: Image) -> Self {
        let (width, height) = image.size();
        let state = Snapshot {
            crop: Pixels {
                x: 0,
                y: 0,
                width,
                height,
            },
            marks: Vec::new(),
        };
        Self {
            original: image,
            clean: state.clone(),
            state,
            cropped: OnceLock::new(),
            preview: None,
            tool: Tool::default(),
            style: Style::default(),
            selected: None,
            text: None,
            crop_draft: None,
            undo: Vec::new(),
            redo: Vec::new(),
            drag: None,
            next_id: 1,
            seed: 0,
        }
    }

    /// Set per-editor noise before presenting the first blur preview.
    pub fn set_blur_seed(&mut self, seed: u64) {
        self.seed = seed;
        self.preview = None;
    }

    /// The current unannotated, possibly cropped capture.
    pub fn image(&self) -> &Image {
        if self.image_size() == self.original.size() {
            return &self.original;
        }
        self.cropped.get_or_init(|| {
            self.original
                .crop(self.state.crop)
                .expect("editor crop stays within the original")
        })
    }

    /// Current canvas dimensions in native pixels.
    pub fn image_size(&self) -> (u32, u32) {
        (self.state.crop.width, self.state.crop.height)
    }

    /// Current marks in paint order, including a live drawing draft.
    pub fn marks(&self) -> &[Mark] {
        &self.state.marks
    }

    /// Current drawing tool.
    pub fn tool(&self) -> Tool {
        self.tool
    }

    /// Tool represented by the style controls.
    pub fn style_tool(&self) -> Tool {
        self.selected().map_or(self.tool, |mark| match mark.shape {
            Shape::Arrow(_) => Tool::Arrow,
            Shape::Rectangle(_) => Tool::Rectangle,
            Shape::Ellipse(_) => Tool::Ellipse,
            Shape::Highlighter(_) => Tool::Highlighter,
            Shape::Blur(_) => Tool::Blur,
            Shape::Text { .. } => Tool::Text,
        })
    }

    /// Current controls, synchronized when selecting a mark.
    pub fn style(&self) -> Style {
        self.style
    }

    /// The selected mark, if one is active.
    pub fn selected(&self) -> Option<&Mark> {
        self.state
            .marks
            .iter()
            .find(|mark| Some(mark.id) == self.selected)
    }

    /// Measured editing field bounds and pending text for the active text mark.
    pub fn text_input(&self) -> Option<(Rect, &str)> {
        self.text
            .as_ref()
            .map(|text| (text.bounds, text.value.as_str()))
    }

    /// Current crop draft in native pixels.
    pub fn crop_draft(&self) -> Option<Rect> {
        self.crop_draft
    }

    /// Whether Undo can return to an earlier edit.
    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    /// Whether Redo can recover an undone edit.
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// Editor canvas in points, constrained to 80 percent of the visible frame without enlargement.
    pub fn canvas_size(&self, visible_frame: Rect) -> (f64, f64) {
        let (width, height) = self.image_size();
        let width = f64::from(width) / self.scale();
        let height = f64::from(height) / self.scale();
        let ratio = (0.8 * visible_frame.width / width)
            .min(0.8 * visible_frame.height / height)
            .clamp(0.0, 1.0);
        (width * ratio, height * ratio)
    }

    /// Pick a tool, committing text and initializing or clearing the crop draft.
    pub fn pick_tool(&mut self, tool: Tool) {
        self.commit_text();
        let previous = self.tool;
        self.tool = tool;
        if tool != previous && tool != Tool::Select {
            self.selected = None;
        }
        if tool == Tool::Crop && previous != Tool::Crop {
            self.crop_draft = Some(self.bounds());
        } else if tool != Tool::Crop {
            self.crop_draft = None;
        }
    }

    /// Change style controls and restyle the selected mark as one undo step.
    pub fn set_style(&mut self, mut style: Style, text: &impl Text) {
        style.text_size = style
            .text_size
            .clamp(TEXT_SIZES[0], TEXT_SIZES[TEXT_SIZES.len() - 1]);
        self.style = style;
        let Some(index) = self.selected_index() else {
            return;
        };
        let mut mark = self.state.marks[index].clone();
        if matches!(mark.shape, Shape::Blur(_)) {
            mark.style.blur = style.blur;
        } else {
            mark.style.color = style.color;
            if mark.uses_stroke() {
                mark.style.stroke = style.stroke;
            }
            if let Shape::Text { bounds, value } = &mut mark.shape {
                mark.style.text_size = style.text_size;
                *bounds = render::text_bounds(
                    value,
                    Point {
                        x: bounds.x,
                        y: bounds.y,
                    },
                    self.scale(),
                    style,
                    text,
                );
            }
        }
        if mark == self.state.marks[index] {
            return;
        }
        if !self
            .text
            .as_ref()
            .is_some_and(|text| text.id == mark.id && text.is_new)
        {
            self.record();
        }
        self.state.marks[index] = mark;
        let scale = self.scale();
        if let Some(draft) = &mut self.text {
            draft.bounds = render::text_bounds(
                &draft.value,
                Point {
                    x: draft.bounds.x,
                    y: draft.bounds.y,
                },
                scale,
                style,
                text,
            );
        }
    }

    /// The next and previous available text size around the current size.
    pub fn text_size_steps(&self) -> (Option<u32>, Option<u32>) {
        let size = self.style.text_size;
        (
            TEXT_SIZES.into_iter().find(|preset| *preset > size),
            TEXT_SIZES.into_iter().rev().find(|preset| *preset < size),
        )
    }

    /// Begin drawing or grab the selected mark or crop.
    pub fn pointer_down(&mut self, point: Point) {
        if !valid_point(point) {
            return;
        }
        self.commit_text();
        let drag = if self.tool == Tool::Crop {
            self.crop_draft.map_or(Drag::Idle, |draft| {
                Drag::crop(point, draft, self.bounds(), self.scale())
            })
        } else if self.tool == Tool::Select || self.selected_owns(point) {
            let selected = self
                .selected()
                .and_then(|mark| {
                    Grip::of(mark, point, self.scale()).map(|grip| (mark.clone(), Some(grip)))
                })
                .or_else(|| {
                    self.hit(point, HitMode::Interior)
                        .map(|mark| (mark.clone(), None))
                });
            self.selected = None;
            if let Some((mark, grip)) = selected {
                self.select_mark(&mark, EditText::KeepClosed);
                Drag::Move {
                    start: point,
                    mark,
                    grip,
                    recorded: false,
                }
            } else {
                Drag::Select
            }
        } else {
            self.selected = None;
            let rect = between(point, point);
            let shape = match self.tool {
                Tool::Arrow => Some(Shape::Arrow([point, point])),
                Tool::Blur => Some(Shape::Blur(rect)),
                Tool::Rectangle => Some(Shape::Rectangle(rect)),
                Tool::Highlighter => Some(Shape::Highlighter(rect)),
                Tool::Ellipse => Some(Shape::Ellipse(rect)),
                _ => None,
            };
            if let Some(shape) = shape {
                let id = self.take_id();
                self.state.marks.push(Mark {
                    id,
                    shape,
                    style: self.style,
                });
                Drag::Draw { start: point, id }
            } else {
                Drag::Text
            }
        };
        self.drag = Some(drag);
    }

    /// Update the live pointer gesture in image pixels.
    pub fn pointer_move(&mut self, point: Point) {
        if !valid_point(point) {
            return;
        }
        let Some(mut drag) = self.drag.take() else {
            return;
        };
        match &mut drag {
            Drag::Crop { .. } => {
                if let Some(rect) = drag.crop_to(point, self.bounds()) {
                    self.crop_draft = Some(rect);
                }
            }
            Drag::Move {
                start,
                mark,
                grip,
                recorded,
            } => {
                if let Some(index) = self.selected_index() {
                    let updated = geometry::reshape(mark, *start, *grip, point);
                    if updated != self.state.marks[index] {
                        if !*recorded {
                            self.record();
                            *recorded = true;
                        }
                        self.state.marks[index] = updated;
                    }
                }
            }
            Drag::Draw { start, id } => {
                if let Some(mark) = self.state.marks.iter_mut().find(|mark| mark.id == *id) {
                    if let Shape::Arrow(points) = &mut mark.shape {
                        points[1] = point;
                    } else {
                        mark.set_bounds(between(*start, point));
                    }
                }
            }
            Drag::Idle | Drag::Select | Drag::Text => {}
        }
        self.drag = Some(drag);
    }

    /// Finish drawing or editing, using the gesture distance in view points to recognize taps.
    pub fn pointer_up(&mut self, point: Point, view_distance: f64, text: &impl Text) {
        const TAP_DISTANCE: f64 = 7.0;
        let Some(drag) = self.drag.take() else {
            return;
        };
        if !valid_point(point) {
            return;
        }
        let tap = view_distance < TAP_DISTANCE;
        match drag {
            Drag::Draw { start, id } => {
                if let Some(index) = self.state.marks.iter().position(|mark| mark.id == id) {
                    let mut mark = self.state.marks.remove(index);
                    if tap {
                        self.select_existing(point);
                    } else {
                        if let Shape::Arrow(points) = &mut mark.shape {
                            points[1] = point;
                        } else {
                            mark.set_bounds(between(start, point));
                        }
                        self.record();
                        self.state.marks.push(mark);
                        self.selected = Some(id);
                    }
                }
            }
            Drag::Move {
                recorded: false, ..
            }
            | Drag::Select
                if tap =>
            {
                self.selected = None;
                if let Some(mark) = self.hit(point, HitMode::Interior).cloned() {
                    self.select_mark(&mark, EditText::Open);
                }
            }
            Drag::Text if tap && contains(self.bounds(), point) && !self.select_existing(point) => {
                let id = self.take_id();
                let bounds = render::text_bounds("", point, self.scale(), self.style, text);
                self.state.marks.push(Mark {
                    id,
                    shape: Shape::Text {
                        bounds,
                        value: String::new(),
                    },
                    style: self.style,
                });
                self.selected = Some(id);
                self.text = Some(TextEdit {
                    id,
                    value: String::new(),
                    bounds,
                    is_new: true,
                });
            }
            Drag::Crop {
                operation: geometry::Crop::Draw(original),
                ..
            } if tap => self.crop_draft = Some(original),
            _ => {}
        }
    }

    /// Update the single-line field without adding undo steps for successive characters.
    pub fn edit_text(&mut self, value: String, text: &impl Text) {
        let scale = self.scale();
        if let Some(draft) = &mut self.text {
            let origin = Point {
                x: draft.bounds.x,
                y: draft.bounds.y,
            };
            draft.bounds = render::text_bounds(value.trim(), origin, scale, self.style, text);
            draft.value = value;
        }
    }

    /// Trim pending text, dropping a blank draft or deleting cleared existing text.
    pub fn commit_text(&mut self) {
        let Some(edit) = self.text.take() else {
            return;
        };
        let Some(index) = self.state.marks.iter().position(|mark| mark.id == edit.id) else {
            return;
        };
        let value = edit.value.trim();
        if edit.is_new {
            let mut mark = self.state.marks.remove(index);
            if value.is_empty() {
                self.selected = None;
                return;
            }
            self.record();
            mark.shape = Shape::Text {
                bounds: edit.bounds,
                value: value.to_owned(),
            };
            self.state.marks.push(mark);
        } else if !matches!(&self.state.marks[index].shape, Shape::Text { value: old, .. } if old == value)
        {
            self.record();
            if value.is_empty() {
                self.state.marks.remove(index);
                self.selected = None;
            } else {
                self.state.marks[index].shape = Shape::Text {
                    bounds: edit.bounds,
                    value: value.to_owned(),
                };
            }
        }
    }

    /// Delete the selected mark, keeping a committed mark in the undo history.
    pub fn delete_selected(&mut self) {
        let Some(index) = self.selected_index() else {
            return;
        };
        if !self.text.as_ref().is_some_and(|text| text.is_new) {
            self.record();
        }
        self.state.marks.remove(index);
        self.selected = None;
        self.text = None;
    }

    /// Clear selection without changing the marks.
    pub fn deselect(&mut self) {
        self.selected = None;
    }

    /// Commit the crop on nearest pixel edges and translate all marks with the retained pixels.
    pub fn apply_crop(&mut self) {
        let crop = self.crop_draft.take();
        self.tool = Tool::Select;
        let Some(rect) = crop.map(|crop| snap(crop, self.bounds())).filter(|rect| {
            *rect != self.bounds() && rect.width >= MIN_CROP_SIDE && rect.height >= MIN_CROP_SIDE
        }) else {
            return;
        };
        let pixels = Pixels {
            x: self.state.crop.x + rect.x as u32,
            y: self.state.crop.y + rect.y as u32,
            width: rect.width as u32,
            height: rect.height as u32,
        };
        self.record();
        self.state.crop = pixels;
        self.cropped.take();
        self.preview = None;
        for mark in &mut self.state.marks {
            mark.offset(-rect.x, -rect.y);
        }
        self.selected = None;
    }

    /// Restore the previous edit.
    pub fn undo(&mut self) {
        self.commit_text();
        if let Some(snapshot) = self.undo.pop() {
            let previous = self.restore(snapshot);
            self.redo.push(previous);
        }
    }

    /// Reapply the most recently undone edit.
    pub fn redo(&mut self) {
        self.commit_text();
        if let Some(snapshot) = self.redo.pop() {
            let previous = self.restore(snapshot);
            self.undo.push(previous);
        }
    }

    /// Whether closing would lose changes since opening or the last successful handoff.
    pub fn is_dirty(&self) -> bool {
        !self.finished().same(&self.clean)
    }

    /// Record a successful drag of the document that was offered to its recipient.
    pub fn mark_drag_exported(&mut self, drag: &DragExport) {
        if drag.folder.is_some() {
            self.clean = drag.state.clone();
        }
    }

    /// Capture the current document for deferred drag rendering, without marking it exported.
    pub fn begin_drag_export(&self) -> DragExport {
        self.begin_named_drag_export("Screenshot")
    }

    /// Capture the document for drag export with a caller-supplied screenshot name.
    pub fn begin_named_drag_export(&self, stem: &str) -> DragExport {
        DragExport {
            original: self.original.clone(),
            state: self.finished(),
            seed: self.seed,
            folder: None,
            name: format!("{stem}.png"),
        }
    }

    /// Render a preview using the same ordered layers as the export, omitting the live text field.
    ///
    /// # Errors
    /// Returns an error if the image or text layers could not be rendered.
    pub fn preview(&self, text: &impl Text) -> Result<Image, Error> {
        render::Raster::new(self.image().clone(), 1.0).draw(
            &self.original,
            &self.state,
            self.text.as_ref().map(|edit| edit.id),
            self.seed,
            text,
        )
    }

    /// Render the preview within the supplied pixel dimensions.
    ///
    /// # Errors
    /// Returns an error if the image or text layers could not be rendered.
    pub fn fitted_preview(&mut self, limit: (u32, u32), text: &impl Text) -> Result<Image, Error> {
        let crop = self.state.crop;
        let zoom = (f64::from(limit.0.max(1)) / f64::from(crop.width))
            .min(f64::from(limit.1.max(1)) / f64::from(crop.height))
            .min(1.0);
        let size = (
            (f64::from(crop.width) * zoom).round().max(1.0) as u32,
            (f64::from(crop.height) * zoom).round().max(1.0) as u32,
        );
        if self
            .preview
            .as_ref()
            .is_none_or(|(previous, bounds, _)| *previous != crop || *bounds != limit)
        {
            let image = self.original.sample_region(crop, size)?;
            self.preview = Some((crop, limit, render::Raster::new(image, zoom)));
        }
        let (_, _, raster) = self.preview.as_mut().ok_or(Error::Capture)?;
        raster.draw(
            &self.original,
            &self.state,
            self.text.as_ref().map(|edit| edit.id),
            self.seed,
            text,
        )
    }

    /// Render full-resolution output, committing pending text in the rendered copy.
    ///
    /// # Errors
    /// Returns an error if the image or text layers could not be rendered.
    pub fn render(&self, text: &impl Text) -> Result<Image, Error> {
        render::Raster::new(self.image().clone(), 1.0).draw(
            &self.original,
            &self.finished(),
            None,
            self.seed,
            text,
        )
    }

    fn finished(&self) -> Snapshot {
        let mut snapshot = self.state.clone();
        if let Some(edit) = &self.text
            && let Some(index) = snapshot.marks.iter().position(|mark| mark.id == edit.id)
        {
            let value = edit.value.trim();
            if value.is_empty() {
                snapshot.marks.remove(index);
            } else {
                let mark = &mut snapshot.marks[index];
                mark.shape = Shape::Text {
                    bounds: edit.bounds,
                    value: value.to_owned(),
                };
            }
        }
        snapshot
    }

    fn record(&mut self) {
        self.undo.push(self.state.clone());
        if self.undo.len() > UNDO_LIMIT {
            self.undo.remove(0);
        }
        self.redo.clear();
    }

    fn restore(&mut self, snapshot: Snapshot) -> Snapshot {
        self.drag = None;
        self.selected = None;
        let previous = std::mem::replace(&mut self.state, snapshot);
        if previous.crop != self.state.crop {
            self.cropped.take();
            self.preview = None;
        }
        self.crop_draft = (self.tool == Tool::Crop).then(|| self.bounds());
        previous
    }

    fn scale(&self) -> f64 {
        self.original.scale().max(0.1)
    }

    fn bounds(&self) -> Rect {
        let (width, height) = self.image_size();
        Rect {
            x: 0.0,
            y: 0.0,
            width: f64::from(width),
            height: f64::from(height),
        }
    }

    fn take_id(&mut self) -> u64 {
        let id = self.next_id;
        self.next_id = self.next_id.wrapping_add(1);
        id
    }

    fn selected_index(&self) -> Option<usize> {
        self.state
            .marks
            .iter()
            .position(|mark| Some(mark.id) == self.selected)
    }

    fn selected_owns(&self, point: Point) -> bool {
        self.selected().is_some_and(|mark| {
            Grip::of(mark, point, self.scale()).is_some()
                || self
                    .hit(point, HitMode::Interior)
                    .is_some_and(|hit| hit.id == mark.id)
        })
    }

    fn hit(&self, point: Point, mode: HitMode) -> Option<&Mark> {
        self.state
            .marks
            .iter()
            .rev()
            .find(|mark| hit(mark, point, self.scale(), mode))
    }

    fn select_existing(&mut self, point: Point) -> bool {
        self.selected = None;
        let Some(mark) = self.hit(point, HitMode::Edge).cloned() else {
            return false;
        };
        self.tool = Tool::Select;
        self.select_mark(&mark, EditText::Open);
        true
    }

    fn select_mark(&mut self, mark: &Mark, text: EditText) {
        self.selected = Some(mark.id);
        if matches!(mark.shape, Shape::Blur(_)) {
            self.style.blur = mark.style.blur;
        } else {
            self.style.color = mark.style.color;
        }
        if mark.uses_stroke() {
            self.style.stroke = mark.style.stroke;
        }
        if let Shape::Text { bounds, value } = &mark.shape {
            self.style.text_size = mark.style.text_size;
            if matches!(text, EditText::Open) {
                self.text = Some(TextEdit {
                    id: mark.id,
                    bounds: *bounds,
                    value: value.clone(),
                    is_new: false,
                });
            }
        }
    }
}

#[derive(Clone, Copy)]
enum HitMode {
    Edge,
    Interior,
}

enum EditText {
    Open,
    KeepClosed,
}

/// A deferred PNG file promise. Keep it alive until the editor closes to retain its temporary file.
#[derive(Debug)]
pub struct DragExport {
    original: Image,
    state: Snapshot,
    seed: u64,
    folder: Option<TempDir>,
    name: String,
}

/// Keeps a written drag file available for its recipient until dropped.
#[derive(Debug)]
pub struct DragFile {
    _folder: TempDir,
}

impl DragExport {
    /// Render the promised file on demand, reusing the file if the recipient requests it again.
    ///
    /// # Errors
    /// Returns an error if the PNG cannot be rendered or the temporary file cannot be written.
    pub fn write(&mut self, temp_directory: &Path, text: &impl Text) -> Result<PathBuf, Error> {
        if let Some(folder) = &self.folder {
            return Ok(folder.path().join(&self.name));
        }
        if Path::new(&self.name)
            .file_name()
            .and_then(|name| name.to_str())
            != Some(&self.name)
        {
            return Err(Error::Unavailable);
        }
        let crop = self.state.crop;
        let image = self
            .original
            .sample_region(crop, (crop.width, crop.height))?;
        let png = render::Raster::new(image, 1.0)
            .draw(&self.original, &self.state, None, self.seed, text)?
            .png()?;
        let directory = tempfile::tempdir_in(temp_directory).map_err(Error::Save)?;
        let path = directory.path().join(&self.name);
        let mut file = std::fs::File::create_new(&path).map_err(Error::Save)?;
        file.write_all(&png).map_err(Error::Save)?;
        self.folder = Some(directory);
        Ok(path)
    }

    /// Keep the file from a successful write and release the rendering inputs.
    pub fn into_file(self) -> Option<DragFile> {
        self.folder.map(|folder| DragFile { _folder: folder })
    }
}

#[cfg(test)]
mod tests;
