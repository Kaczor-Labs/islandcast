// Ported from Tinycast, BrightnessSettingsView.swift, BrightnessDisplayRow.swift and
// DisplaySoundAddon.swift, fa0347111, AGPL-3.0-or-later.

use std::collections::HashMap;

use gpui_kit::base::slider::{SliderEvent, SliderState};
use gpui_kit::component::button::Button;
use gpui_kit::component::{Sizable, slider::Slider};
use gpui_kit::{
    AnyElement, Context, Entity, EventEmitter, ScrollHandle, Subscription, Window, div, prelude::*,
    px,
};
use islandcast_core::display_sound::{
    BrightnessControl, BrightnessLevel, BrightnessRow, DisplayId, Fraction, Screen, Switch,
    TapAvailability, Toggle,
};

use crate::display_sound::readout;
use crate::form::{self, Row};
use crate::images::{Images, Weight};
use crate::theme::{self, font, size};

#[derive(Clone, Debug, PartialEq)]
pub struct DisplayRow {
    screen: Screen,
    level: BrightnessLevel,
    requested: Option<f64>,
    caption: &'static str,
    enabled: bool,
    failed: bool,
}

impl From<&BrightnessRow> for DisplayRow {
    fn from(row: &BrightnessRow) -> Self {
        Self {
            screen: row.screen.clone(),
            level: row.level(),
            requested: None,
            caption: row.caption(),
            enabled: row.slider_enabled(),
            failed: row.failed(),
        }
    }
}

impl DisplayRow {
    pub fn id(&self) -> &DisplayId {
        &self.screen.id
    }

    pub fn set_requested_value(&mut self, value: f64) {
        self.requested = Some(value.clamp(self.level.minimum(), 1.0));
    }

    pub fn preview(screen: Screen, level: f64, control: BrightnessControl) -> Self {
        Self {
            screen,
            level: BrightnessLevel::new(level, control, Switch::On),
            requested: None,
            caption: match control {
                BrightnessControl::System => "Built-in",
                BrightnessControl::Ddc => "DDC",
                BrightnessControl::WriteOnlyDdc => "DDC, no reply",
                BrightnessControl::Software => "Software dimming",
            },
            enabled: true,
            failed: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Options {
    switches: [Switch; Toggle::ALL.len()],
    pub tap: TapAvailability,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            switches: [Switch::On; Toggle::ALL.len()],
            tap: TapAvailability::Unavailable,
        }
    }
}

impl Options {
    pub fn get(&self, toggle: Toggle) -> Switch {
        self.switches[toggle as usize]
    }

    pub fn set(&mut self, toggle: Toggle, enabled: Switch) {
        self.switches[toggle as usize] = enabled;
    }
}

#[derive(Debug)]
pub enum Change {
    Toggle(Toggle, Switch),
    Brightness(DisplayId, f64),
    OpenAccessibility,
    RefreshPermissions,
}

pub struct Controls {
    options: Options,
    rows: Option<Vec<DisplayRow>>,
}

impl EventEmitter<Change> for Controls {}

impl Controls {
    pub fn new(options: Options, rows: Option<Vec<DisplayRow>>) -> Self {
        Self { options, rows }
    }

    pub fn set_options(&mut self, options: Options, cx: &mut Context<Self>) {
        if self.options != options {
            self.options = options;
            cx.notify();
        }
    }

    pub fn set_rows(&mut self, rows: Option<Vec<DisplayRow>>, cx: &mut Context<Self>) {
        // A failed write can leave the model's confirmed value unchanged while the slider moved.
        self.rows = rows;
        cx.notify();
    }
}

struct RowSlider {
    state: Entity<SliderState>,
    minimum: f32,
    _changes: Subscription,
}

pub struct DisplaySound {
    controls: Entity<Controls>,
    images: Images,
    sliders: HashMap<DisplayId, RowSlider>,
    scroll: ScrollHandle,
    _subscriptions: [Subscription; 2],
}

impl DisplaySound {
    pub fn new(
        controls: Entity<Controls>,
        images: Images,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let observed = cx.observe_in(&controls, window, |page, _, window, cx| {
            page.update_sliders(window, cx)
        });
        let activation = cx.observe_window_activation(window, |page, window, cx| {
            if window.is_window_active() {
                page.controls
                    .update(cx, |_, cx| cx.emit(Change::RefreshPermissions));
            }
        });
        let mut page = Self {
            controls,
            images,
            sliders: HashMap::new(),
            scroll: ScrollHandle::new(),
            _subscriptions: [observed, activation],
        };
        page.update_sliders(window, cx);
        page
    }

    fn update_sliders(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let rows = self.controls.read(cx).rows.clone().unwrap_or_default();
        self.sliders
            .retain(|id, _| rows.iter().any(|row| row.screen.id == *id));
        for row in rows {
            let id = row.screen.id;
            let minimum = row.level.minimum() as f32;
            let value = row.requested.unwrap_or_else(|| row.level.value()) as f32;
            if let Some(slider) = self
                .sliders
                .get(&id)
                .filter(|slider| slider.minimum == minimum)
            {
                if slider.state.read(cx).value().start() != value {
                    slider
                        .state
                        .update(cx, |slider, cx| slider.set_value(value, window, cx));
                }
                continue;
            }
            let state = cx.new(|_| {
                SliderState::new()
                    .min(minimum)
                    .max(1.0)
                    .step(0.001)
                    .default_value(value)
            });
            let display = id.clone();
            let changes = cx.subscribe(&state, move |page, _, event: &SliderEvent, cx| {
                if let SliderEvent::Change(value) = event {
                    let change = Change::Brightness(display.clone(), f64::from(value.start()));
                    page.controls.update(cx, |_, cx| cx.emit(change));
                    cx.notify();
                }
            });
            self.sliders.insert(
                id,
                RowSlider {
                    state,
                    minimum,
                    _changes: changes,
                },
            );
        }
        cx.notify();
    }

    fn toggle(&mut self, toggle: Toggle, options: &Options) -> Vec<AnyElement> {
        let label = toggle.label();
        let controls = self.controls.clone();
        let enabled = options.get(toggle).enabled();
        let mut row = Row::new(label).feature().trailing(form::switch(
            label,
            label,
            enabled,
            move |on, _, cx| {
                let switch = if on { Switch::On } else { Switch::Off };
                controls.update(cx, |_, cx| cx.emit(Change::Toggle(toggle, switch)));
            },
        ));
        let subtitle = match toggle {
            Toggle::DisplayBrightness => {
                "Brightness keys control every display, external ones too."
            }
            Toggle::ExtraDimming => {
                "Brightness keys dim past the lowest backlight level until sleep, reconnect or quit."
            }
            Toggle::StopMusicOpening => "",
            Toggle::ResumeLastPlayer => Toggle::RESUME_DESCRIPTION,
            Toggle::VolumeInIsland => {
                "Replaces the macOS volume overlay. Volume keys also reach a monitor's own speakers."
            }
        };
        if !subtitle.is_empty() {
            row = row.subtitle(subtitle);
        }
        let mut rows = vec![row.build()];
        if enabled
            && !matches!(toggle, Toggle::ExtraDimming | Toggle::ResumeLastPlayer)
            && options.tap == TapAvailability::NeedsAccessibility
        {
            let controls = self.controls.clone();
            rows.push(
                Row::new("Needs Accessibility access")
                    .icon(self.images.symbol(
                        "exclamationmark.triangle.fill",
                        font::MENU_SYMBOL,
                        Weight::Regular,
                        theme::text_secondary(),
                        size::MENU_ICON,
                    ))
                    .trailing(
                        Button::new(("display-sound-accessibility", toggle as usize))
                            .small()
                            .label("Grant Access…")
                            .on_click(move |_, _, cx| {
                                controls.update(cx, |_, cx| cx.emit(Change::OpenAccessibility))
                            }),
                    )
                    .build(),
            );
        }
        rows
    }

    fn display(&mut self, row: &DisplayRow, cx: &mut Context<Self>) -> Option<AnyElement> {
        let slider = self.sliders.get(&row.screen.id)?;
        let value = slider.state.read(cx).value().start();
        let minimum = slider.minimum;
        let percent = Fraction::new((value - minimum) / (1.0 - minimum))?.percent();
        let caption = if row.failed {
            "Not responding"
        } else {
            row.caption
        };
        let glyph = if row.screen.built_in {
            "laptopcomputer"
        } else {
            "display"
        };
        Some(
            Row::new(row.screen.label().to_owned())
                .subtitle(caption)
                .icon(self.images.symbol(
                    glyph,
                    font::MENU_SYMBOL,
                    Weight::Regular,
                    theme::text_secondary(),
                    size::MENU_ICON,
                ))
                .trailing(
                    div().w(px(160.0)).child(
                        Slider::new(&slider.state)
                            .disabled(!row.enabled)
                            .accessibility_label(format!("Brightness of {}", row.screen.label())),
                    ),
                )
                .trailing(readout(format!("{percent}%")))
                .build(),
        )
    }
}

impl Render for DisplaySound {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let state = self.controls.read(cx);
        let options = state.options.clone();
        let rows = state.rows.clone();
        let display = self.toggle(Toggle::DisplayBrightness, &options);
        let mut sections = vec![form::section(Some("Display"), display)];
        if options.get(Toggle::DisplayBrightness).enabled() {
            let mut brightness = self.toggle(Toggle::ExtraDimming, &options);
            if let Some(rows) = rows {
                if rows.is_empty() {
                    brightness.push(Row::new("No display can be controlled.").build());
                }
                brightness.extend(rows.iter().filter_map(|row| self.display(row, cx)));
            }
            sections.push(form::section(
                Some(Toggle::DisplayBrightness.label()),
                brightness,
            ));
        }
        let mut sound = self.toggle(Toggle::StopMusicOpening, &options);
        if options.get(Toggle::StopMusicOpening).enabled() {
            sound.extend(self.toggle(Toggle::ResumeLastPlayer, &options));
        }
        sound.extend(self.toggle(Toggle::VolumeInIsland, &options));
        sections.push(form::section(Some("Sound"), sound));
        form::page("display-sound-settings", &self.scroll, sections)
    }
}
