//! Settings navigation and editable preview pages.

use std::fmt;

use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme, Icon, Sizable,
    empty::{Empty, EmptyHeader, EmptyTitle},
    h_flex,
    input::{Input, InputState},
    setting::{
        SelectIndex, SettingField, SettingGroup, SettingItem, SettingPage, SettingSection,
        Settings, SettingsState,
    },
    slider::{Slider, SliderState, SliderValue},
    switch::Switch,
    table::{Table, TableBody, TableCell, TableHead, TableHeader, TableRow},
};
use gpui_kit::{
    App, AppContext, Context, Entity, Render, SharedString, Subscription, Window, div, prelude::*,
};

use crate::island::{Activity, ActivityView};

const SECTIONS: &[(&str, &[(&str, IconName)])] = &[
    (
        "ISLANDCAST",
        &[
            ("General", IconName::Settings),
            ("Permissions", IconName::Shield),
            ("Backup", IconName::Archive),
            ("About", IconName::Info),
        ],
    ),
    (
        "LAUNCHER",
        &[
            ("Applications", IconName::AppWindow),
            ("System Actions", IconName::Power),
            ("Quicklinks", IconName::Link),
            ("Snippets", IconName::TextCursorInput),
            ("Emoji & Symbols", IconName::Sticker),
            ("Scripts & Tools", IconName::Terminal),
        ],
    ),
    (
        "CLIPBOARD & FINDER",
        &[
            ("Clipboard History", IconName::Clipboard),
            ("Paste & Copy", IconName::Copy),
            ("Finder", IconName::Folder),
        ],
    ),
    (
        "KEYBOARD & WINDOWS",
        &[
            ("Hyper Key", IconName::Command),
            ("Keyboard & Mouse", IconName::Keyboard),
            ("Window Management", IconName::PanelsTopLeft),
        ],
    ),
    (
        "CAPTURE & DOWNLOADS",
        &[
            ("Capture", IconName::Camera),
            ("Downloads", IconName::Download),
        ],
    ),
    (
        "MAC",
        &[
            ("Display", IconName::Monitor),
            ("Sound", IconName::Volume2),
            ("iPhone Backups", IconName::Smartphone),
        ],
    ),
];

/// Filled pages that can be opened by the host.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SettingsPage {
    /// Command aliases, shortcuts and visibility.
    #[default]
    SystemActions,
    /// Display feedback and brightness preview.
    Display,
}

impl SettingsPage {
    fn index(self) -> SelectIndex {
        let title = match self {
            Self::SystemActions => "System Actions",
            Self::Display => "Display",
        };
        let page_ix = SECTIONS
            .iter()
            .flat_map(|(_, pages)| pages.iter())
            .position(|(name, _)| *name == title)
            .unwrap_or_default();
        SelectIndex {
            page_ix,
            group_ix: None,
        }
    }
}

/// Initial values for one command row.
#[must_use]
#[derive(Clone, Debug)]
pub struct SystemCommand {
    id: SharedString,
    title: SharedString,
    icon: IconName,
    alias: SharedString,
    shortcut: SharedString,
    visible: bool,
}

impl SystemCommand {
    /// Initialize a visible command with empty optional fields.
    pub fn new(
        id: impl Into<SharedString>,
        title: impl Into<SharedString>,
        icon: IconName,
    ) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            icon,
            alias: "".into(),
            shortcut: "".into(),
            visible: true,
        }
    }

    /// Initialize the editable search alias.
    pub fn with_alias(mut self, alias: impl Into<SharedString>) -> Self {
        self.alias = alias.into();
        self
    }

    /// Initialize the editable shortcut field.
    pub fn with_shortcut(mut self, shortcut: impl Into<SharedString>) -> Self {
        self.shortcut = shortcut.into();
        self
    }

    /// Initialize the row hidden from search.
    pub fn hidden(mut self) -> Self {
        self.visible = false;
        self
    }
}

/// Initial values for the Display page.
#[must_use]
#[derive(Clone, Copy, Debug)]
pub struct DisplaySettings {
    brightness: u8,
    show_brightness: bool,
    show_on_all_displays: bool,
}

impl DisplaySettings {
    /// Set the initial level and enable brightness feedback.
    pub fn new(brightness: u8) -> Self {
        Self {
            brightness,
            show_brightness: true,
            show_on_all_displays: false,
        }
    }

    /// Start with brightness feedback disabled.
    pub fn without_brightness_feedback(mut self) -> Self {
        self.show_brightness = false;
        self
    }

    /// Start with display feedback enabled on all displays.
    pub fn on_all_displays(mut self) -> Self {
        self.show_on_all_displays = true;
        self
    }
}

struct CommandRow {
    command: SystemCommand,
    alias: Entity<InputState>,
    shortcut: Entity<InputState>,
}

/// Owns the editable input and preview state for a settings window.
pub struct SettingsView {
    navigation: Entity<SettingsState>,
    commands: Vec<CommandRow>,
    system_actions_enabled: bool,
    show_brightness: bool,
    show_on_all_displays: bool,
    brightness: Entity<SliderState>,
    _brightness_subscription: Subscription,
}

impl fmt::Debug for SettingsView {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SettingsView")
            .field("show_brightness", &self.show_brightness)
            .field("show_on_all_displays", &self.show_on_all_displays)
            .finish_non_exhaustive()
    }
}

impl SettingsView {
    /// Initialize the settings window with command and display values from the caller.
    pub fn new(
        commands: impl IntoIterator<Item = SystemCommand>,
        display: DisplaySettings,
        page: SettingsPage,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let navigation = cx.new(|cx| {
            let mut state = SettingsState::new(window, cx);
            state.set_selected_index(page.index(), cx);
            state
        });
        let commands = commands
            .into_iter()
            .map(|command| {
                let alias =
                    cx.new(|cx| InputState::new(window, cx).default_value(command.alias.clone()));
                let shortcut = cx
                    .new(|cx| InputState::new(window, cx).default_value(command.shortcut.clone()));
                CommandRow {
                    command,
                    alias,
                    shortcut,
                }
            })
            .collect();
        let brightness = cx.new(|_| {
            SliderState::new()
                .min(0.)
                .max(100.)
                .step(1.)
                .default_value(f32::from(display.brightness.min(100)))
        });
        let brightness_subscription = cx.observe(&brightness, |_, _, cx| cx.notify());
        Self {
            navigation,
            commands,
            system_actions_enabled: true,
            show_brightness: display.show_brightness,
            show_on_all_displays: display.show_on_all_displays,
            brightness,
            _brightness_subscription: brightness_subscription,
        }
    }

    /// Select a page and clear any filter that might hide it.
    pub fn select_page(&mut self, page: SettingsPage, window: &mut Window, cx: &mut Context<Self>) {
        self.navigation.update(cx, |navigation, cx| {
            navigation.set_query("", window, cx);
            navigation.set_selected_index(page.index(), cx);
        });
    }

    fn system_actions(cx: &Context<Self>) -> SettingGroup {
        SettingGroup::new()
            .item(
                Self::toggle(
                    "Enable System Actions",
                    |view| view.system_actions_enabled,
                    |view| &mut view.system_actions_enabled,
                    cx,
                )
                .description("Include system commands when searching the launcher."),
            )
            .item(SettingItem::render({
                let owner = cx.weak_entity();
                move |_, _, cx| {
                    div().children(
                        owner
                            .upgrade()
                            .map(|view| view.read(cx).command_table(&view, cx)),
                    )
                }
            }))
    }

    fn command_table(&self, owner: &Entity<Self>, cx: &App) -> Table {
        let header_color = cx.theme().muted_foreground;
        Table::new()
            .small()
            .accessibility_label("System commands")
            .child(
                TableHeader::new().child(
                    TableRow::new().children([
                        TableHead::new()
                            .text_color(header_color)
                            .col_span(2)
                            .child("Command"),
                        TableHead::new().text_color(header_color).child("Alias"),
                        TableHead::new().text_color(header_color).child("Shortcut"),
                        TableHead::new()
                            .text_color(header_color)
                            .text_right()
                            .child("Show in Launcher"),
                    ]),
                ),
            )
            .child(
                TableBody::new().children(self.commands.iter().enumerate().map(|(index, row)| {
                    let owner = owner.downgrade();
                    let command = &row.command;
                    TableRow::new()
                        .id(command.id.clone())
                        .child(
                            TableCell::new().col_span(2).child(
                                h_flex()
                                    .gap_2()
                                    .child(Icon::new(command.icon).small().flex_none())
                                    .child(div().truncate().child(command.title.clone())),
                            ),
                        )
                        .child(
                            TableCell::new().child(
                                Input::new(&row.alias)
                                    .small()
                                    .aria_label(format!("Alias for {}", command.title)),
                            ),
                        )
                        .child(
                            TableCell::new().child(
                                Input::new(&row.shortcut)
                                    .small()
                                    .aria_label(format!("Shortcut for {}", command.title)),
                            ),
                        )
                        .child(
                            TableCell::new().text_right().child(
                                Switch::new((
                                    gpui_kit::ElementId::from(command.id.clone()),
                                    "visibility",
                                ))
                                .small()
                                .accessibility_label(format!("Show {} in launcher", command.title))
                                .checked(command.visible)
                                .on_change(
                                    move |visible, _, cx| {
                                        _ = owner.update(cx, |view, cx| {
                                            view.commands[index].command.visible = *visible;
                                            cx.notify();
                                        });
                                    },
                                ),
                            ),
                        )
                })),
            )
    }

    fn toggle(
        title: &'static str,
        read: fn(&Self) -> bool,
        get: fn(&mut Self) -> &mut bool,
        cx: &Context<Self>,
    ) -> SettingItem {
        let owner = cx.weak_entity();
        let source = owner.clone();
        SettingItem::new(
            title,
            SettingField::switch(
                move |cx| source.upgrade().is_some_and(|view| read(view.read(cx))),
                move |next, cx| {
                    _ = owner.update(cx, |view, cx| {
                        *get(view) = next;
                        cx.notify();
                    });
                },
            ),
        )
    }

    fn display(&self, cx: &Context<Self>) -> SettingGroup {
        let slider = self.brightness.clone();
        let level = self.brightness.clone();
        SettingGroup::new()
            .item(
                Self::toggle(
                    "Show brightness changes",
                    |view| view.show_brightness,
                    |view| &mut view.show_brightness,
                    cx,
                )
                .description("Show the brightness level in the island."),
            )
            .item(Self::toggle(
                "Show on all displays",
                |view| view.show_on_all_displays,
                |view| &mut view.show_on_all_displays,
                cx,
            ))
            .item(SettingItem::new(
                "Preview brightness",
                SettingField::render(move |_, _, _| {
                    Slider::new(&slider)
                        .w_64()
                        .accessibility_label("Preview brightness")
                }),
            ))
            .item(SettingItem::render(move |_, _, cx: &mut App| {
                let percent = match level.read(cx).value() {
                    SliderValue::Single(value) => value as u8,
                    SliderValue::Range(_, _) => 0,
                };
                h_flex().w_full().justify_center().py_2().child(
                    ActivityView::new(Activity::Level {
                        icon: IconName::Sun,
                        label: "Brightness".into(),
                        percent,
                    })
                    .preview(),
                )
            }))
    }
}

impl Render for SettingsView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut settings = Settings::new("settings").small().state(&self.navigation);
        for (heading, pages) in SECTIONS {
            let mut section = SettingSection::new(*heading);
            for (name, icon) in *pages {
                let group = match *name {
                    "System Actions" => Self::system_actions(cx),
                    "Display" => self.display(cx),
                    _ => SettingGroup::new().item(SettingItem::render(|_, _, _| {
                        Empty::new().py_8().header(
                            EmptyHeader::new()
                                .title(EmptyTitle::new().text_sm().child("No settings to preview")),
                        )
                    })),
                };
                section = section.page(SettingPage::new(*name).icon(Icon::new(*icon)).group(group));
            }
            settings = settings.section(section);
        }
        settings
    }
}
