//! Reusable search palette with command rows, favorites and contextual actions.

use std::{fmt, rc::Rc};

use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme, Icon, IndexPath, Sizable, StyledExt,
    avatar::Avatar,
    badge::Badge,
    button::{Button, ButtonVariants},
    command::{Command, CommandGroup, CommandItem, CommandState},
    empty::{Empty, EmptyHeader, EmptyTitle},
    group_box::GroupBox,
    h_flex,
    kbd::Kbd,
    menu::{PopupMenu, PopupMenuItem},
    popover::Popover,
    tag::Tag,
};
use gpui_kit::{
    Anchor, App, Context, DismissEvent, Entity, EventEmitter, Focusable, KeyBinding, Render,
    SharedString, Subscription, Window, actions, div, prelude::*,
};

use crate::theme::{CLEAR_SURFACE, LAUNCHER_LIST_MAX_HEIGHT, RESULT_KIND_WIDTH};

actions!(
    islandcast_launcher,
    [
        RevealFavorites,
        CloseLauncher,
        ToggleActions,
        FavoriteOne,
        FavoriteTwo,
        FavoriteThree,
        FavoriteFour
    ]
);

/// Register launcher bindings after initializing GPUI Kit.
pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new(
            "down",
            RevealFavorites,
            Some("IslandcastLauncherInitial > Command"),
        ),
        KeyBinding::new(
            "escape",
            CloseLauncher,
            Some("IslandcastLauncher > Command"),
        ),
        KeyBinding::new("cmd-k", ToggleActions, Some("IslandcastLauncher")),
        KeyBinding::new("cmd-1", FavoriteOne, Some("IslandcastLauncher")),
        KeyBinding::new("cmd-2", FavoriteTwo, Some("IslandcastLauncher")),
        KeyBinding::new("cmd-3", FavoriteThree, Some("IslandcastLauncher")),
        KeyBinding::new("cmd-4", FavoriteFour, Some("IslandcastLauncher")),
    ]);
}

/// A named command in the selected result's action menu.
#[derive(Clone, Debug)]
pub struct MenuAction {
    id: &'static str,
    label: SharedString,
}

impl MenuAction {
    /// Supply the ID the consumer receives and the visible action name.
    pub fn new(id: &'static str, label: impl Into<SharedString>) -> Self {
        Self {
            id,
            label: label.into(),
        }
    }
}

/// A result's icon and running status.
#[derive(Clone, Copy, Debug)]
pub enum ResultIcon {
    /// Neutral placeholder while app icons are unavailable.
    Application,
    /// App placeholder with a running indicator.
    RunningApplication,
    /// A kit icon for a command or system action.
    System(IconName),
}

/// A single result supplied by the feature that owns search.
#[must_use]
#[derive(Clone, Debug)]
pub struct ResultRow {
    id: SharedString,
    title: SharedString,
    icon: ResultIcon,
    kind: SharedString,
    subtitle: Option<SharedString>,
    alias: Option<SharedString>,
    keys: Vec<SharedString>,
    primary: MenuAction,
    actions: Vec<MenuAction>,
}

impl ResultRow {
    /// Set the required row content and primary action.
    pub fn new(
        id: impl Into<SharedString>,
        title: impl Into<SharedString>,
        kind: impl Into<SharedString>,
        icon: ResultIcon,
        primary: MenuAction,
    ) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            kind: kind.into(),
            icon,
            subtitle: None,
            alias: None,
            keys: Vec::new(),
            primary,
            actions: Vec::new(),
        }
    }

    /// The stable identity reported when an action is confirmed.
    #[must_use]
    pub fn id(&self) -> &str {
        &self.id
    }

    /// Add detail such as the destination of a quicklink.
    pub fn with_subtitle(mut self, subtitle: impl Into<SharedString>) -> Self {
        self.subtitle = Some(subtitle.into());
        self
    }

    /// Show the exact alias the user can type to find this row.
    pub fn with_alias(mut self, alias: impl Into<SharedString>) -> Self {
        self.alias = Some(alias.into());
        self
    }

    /// Display an assigned shortcut as individual keycaps.
    pub fn with_keys(mut self, keys: &[&str]) -> Self {
        self.keys = keys
            .iter()
            .map(|&key| SharedString::from(key.to_owned()))
            .collect();
        self
    }

    /// Add actions after the primary action.
    pub fn with_actions(mut self, actions: impl IntoIterator<Item = MenuAction>) -> Self {
        self.actions.extend(actions);
        self
    }

    fn item(self) -> CommandItem {
        let accessible_name = match self.icon {
            ResultIcon::RunningApplication => {
                SharedString::from(format!("{}, running", self.title))
            }
            _ => self.title.clone(),
        };
        CommandItem::new()
            .label(accessible_name)
            .child(move |_, cx| {
                let theme = cx.theme();
                let tile = Avatar::new()
                    .small()
                    .rounded(theme.radius_tokens().md)
                    .placeholder(Icon::new(IconName::AppWindow).small())
                    .text_color(theme.muted_foreground);
                let icon = match self.icon {
                    ResultIcon::Application => tile.into_any_element(),
                    ResultIcon::RunningApplication => Badge::new()
                        .dot()
                        .color(theme.foreground)
                        .child(tile)
                        .into_any_element(),
                    ResultIcon::System(icon) => Icon::new(icon).small().into_any_element(),
                };
                h_flex()
                    .w_full()
                    .gap_3()
                    .child(h_flex().w_6().flex_none().justify_center().child(icon))
                    .child(
                        h_flex()
                            .min_w_0()
                            .flex_1()
                            .gap_2()
                            .child(div().truncate().font_medium().child(self.title.clone()))
                            .when_some(self.subtitle.clone(), |row, subtitle| {
                                row.child(
                                    div()
                                        .truncate()
                                        .text_xs()
                                        .text_color(theme.muted_foreground)
                                        .child(subtitle),
                                )
                            }),
                    )
                    .child(
                        h_flex().w_16().flex_none().justify_end().when_some(
                            self.alias.clone(),
                            |cell, alias| {
                                cell.child(Tag::secondary().outline().xsmall().child(alias))
                            },
                        ),
                    )
                    .child(
                        h_flex().w_24().flex_none().gap_1().children(
                            self.keys
                                .iter()
                                .cloned()
                                .map(|key| Kbd::label(key).outline()),
                        ),
                    )
                    .child(
                        div()
                            .w(RESULT_KIND_WIDTH)
                            .flex_none()
                            .text_right()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(self.kind.clone()),
                    )
            })
    }
}

/// A calculator answer prepared by the search provider.
#[derive(Clone, Debug)]
pub struct Calculation {
    expression: SharedString,
    answer: SharedString,
}

impl Calculation {
    /// Show the entered expression and its formatted value.
    pub fn new(expression: impl Into<SharedString>, answer: impl Into<SharedString>) -> Self {
        Self {
            expression: expression.into(),
            answer: answer.into(),
        }
    }

    fn item(self) -> CommandItem {
        CommandItem::new()
            .label(self.answer.clone())
            .child(move |_, cx| {
                GroupBox::new().w_full().child(
                    h_flex()
                        .gap_3()
                        .child(Icon::new(IconName::Calculator).small())
                        .child(
                            div()
                                .min_w_0()
                                .flex_1()
                                .truncate()
                                .text_color(cx.theme().muted_foreground)
                                .child(self.expression.clone()),
                        )
                        .child(div().text_xl().font_medium().child(self.answer.clone())),
                )
            })
    }
}

/// Search providers return rows or one calculator answer.
#[derive(Clone, Debug)]
pub enum SearchResult {
    /// Ranked rows. An empty list shows the empty state.
    Rows(Vec<ResultRow>),
    /// A calculator result with copy and paste actions.
    Calculation(Calculation),
}

/// User intent for the host to handle.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LauncherEvent {
    /// Close the launcher and return to the island.
    Dismissed,
    /// Run one action on a command.
    Invoked {
        row: SharedString,
        action: &'static str,
    },
    /// Use the displayed calculator answer.
    Answer {
        value: SharedString,
        action: &'static str,
    },
}

/// Items shown on the blank page when the user presses Down.
#[must_use]
#[derive(Clone, Debug)]
pub struct BlankPage {
    favorites: Vec<ResultRow>,
    suggestions: Vec<ResultRow>,
}

impl BlankPage {
    /// Favorites are in shortcut order. Suggestions keep the supplied order.
    pub fn new(favorites: Vec<ResultRow>, suggestions: Vec<ResultRow>) -> Self {
        Self {
            favorites,
            suggestions,
        }
    }
}

#[derive(Clone, Debug)]
enum Page {
    SearchOnly,
    Blank,
    Search(SearchResult),
}

#[derive(Clone, Debug)]
struct Selection {
    title: SharedString,
    primary: MenuAction,
    secondary: Vec<MenuAction>,
    target: Target,
}

#[derive(Clone, Debug)]
enum Target {
    Row(SharedString),
    Answer(SharedString),
}

impl Selection {
    fn event(&self, action: &'static str) -> LauncherEvent {
        match &self.target {
            Target::Row(row) => LauncherEvent::Invoked {
                row: row.clone(),
                action,
            },
            Target::Answer(value) => LauncherEvent::Answer {
                value: value.clone(),
                action,
            },
        }
    }
}

impl From<&ResultRow> for Selection {
    fn from(row: &ResultRow) -> Self {
        Self {
            title: row.title.clone(),
            primary: row.primary.clone(),
            secondary: row.actions.clone(),
            target: Target::Row(row.id.clone()),
        }
    }
}

impl Page {
    fn groups(&self, blank: &BlankPage) -> Vec<CommandGroup> {
        match self {
            Self::SearchOnly => Vec::new(),
            Self::Blank => vec![
                CommandGroup::new().label("Favorites").items(
                    blank
                        .favorites
                        .iter()
                        .cloned()
                        .enumerate()
                        .map(|(index, mut row)| {
                            if let Some(key) = ["1", "2", "3", "4"].get(index) {
                                row = row.with_keys(&["⌘", key]);
                            }
                            row.item()
                        }),
                ),
                CommandGroup::new()
                    .label("Suggestions")
                    .items(blank.suggestions.iter().cloned().map(ResultRow::item)),
            ],
            Self::Search(SearchResult::Rows(rows)) => vec![
                CommandGroup::new()
                    .label("Results")
                    .items(rows.iter().cloned().map(ResultRow::item)),
            ],
            Self::Search(SearchResult::Calculation(answer)) => {
                vec![CommandGroup::new().item(answer.clone().item())]
            }
        }
    }

    fn selection(&self, blank: &BlankPage, index: IndexPath) -> Option<Selection> {
        let rows = match self {
            Self::SearchOnly => return None,
            Self::Blank if index.section == 0 => &blank.favorites,
            Self::Blank => &blank.suggestions,
            Self::Search(SearchResult::Rows(rows)) => rows,
            Self::Search(SearchResult::Calculation(answer)) => {
                return Some(Selection {
                    title: answer.answer.clone(),
                    primary: MenuAction::new("copy", "Copy Answer"),
                    secondary: vec![MenuAction::new("paste", "Paste Answer")],
                    target: Target::Answer(answer.answer.clone()),
                });
            }
        };
        rows.get(index.row).map(Selection::from)
    }
}

/// Retains the kit's command state and asks a supplied provider for results.
pub struct Launcher {
    command: Entity<CommandState>,
    search: Box<dyn Fn(&str) -> SearchResult>,
    blank: Rc<BlankPage>,
    page: Rc<Page>,
    menu: Option<(Entity<PopupMenu>, Subscription)>,
}

impl fmt::Debug for Launcher {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Launcher")
            .field("page", &self.page)
            .finish_non_exhaustive()
    }
}

impl Launcher {
    /// Create a palette. Subscribe to [`LauncherEvent`] to close it or run a command.
    pub fn new(
        blank: BlankPage,
        search: impl Fn(&str) -> SearchResult + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            command: cx.new(|cx| CommandState::new(window, cx)),
            search: Box::new(search),
            blank: Rc::new(blank),
            page: Rc::new(Page::SearchOnly),
            menu: None,
        }
    }

    /// Clear the previous search and focus the search field for a new opening.
    pub fn open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.page = Rc::new(Page::SearchOnly);
        self.menu = None;
        self.command
            .update(cx, |command, cx| command.set_query("", window, cx));
        self.command.focus_handle(cx).focus(window, cx);
        cx.notify();
    }

    fn set_query(&mut self, query: &str, cx: &mut Context<Self>) {
        self.page = Rc::new(if query.trim().is_empty() {
            if matches!(*self.page, Page::SearchOnly) {
                Page::SearchOnly
            } else {
                Page::Blank
            }
        } else {
            Page::Search((self.search)(query.trim()))
        });
        cx.notify();
    }

    fn run(&self, index: IndexPath, cx: &mut Context<Self>) {
        if let Some(selection) = self.page.selection(&self.blank, index) {
            cx.emit(selection.event(selection.primary.id));
        }
    }

    fn run_favorite(&self, index: usize, cx: &mut Context<Self>) {
        if matches!(*self.page, Page::Blank) && self.menu.is_none() {
            self.run(IndexPath::new(index), cx);
        } else {
            cx.propagate();
        }
    }

    fn close_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.menu = None;
        self.command.focus_handle(cx).focus(window, cx);
        cx.notify();
    }

    fn toggle_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.menu.is_some() {
            self.close_menu(window, cx);
            return;
        }
        let Some(selection) = self
            .command
            .read(cx)
            .selected_index()
            .and_then(|index| self.page.selection(&self.blank, index))
        else {
            return;
        };
        let owner = cx.weak_entity();
        let menu = PopupMenu::build(window, cx, move |menu, _, _| {
            let mut menu = menu
                .accessibility_label(format!("Actions for {}", selection.title))
                .label(selection.title.clone())
                .separator();
            for action in std::iter::once(&selection.primary).chain(&selection.secondary) {
                let owner = owner.clone();
                let event = selection.event(action.id);
                menu = menu.item(PopupMenuItem::new(action.label.clone()).on_click(
                    move |_, window, cx| {
                        let owner = owner.clone();
                        let event = event.clone();
                        window.defer(cx, move |window, cx| {
                            _ = owner.update(cx, |launcher, cx| {
                                launcher.close_menu(window, cx);
                                cx.emit(event);
                            });
                        });
                    },
                ));
            }
            menu
        });
        let dismissed = cx.subscribe_in(
            &menu,
            window,
            |launcher, _, _: &DismissEvent, window, cx| {
                launcher.close_menu(window, cx);
            },
        );
        self.menu = Some((menu, dismissed));
        cx.notify();
    }

    fn footer(
        &self,
        cx: &Context<Self>,
    ) -> impl Fn(&CommandState, &mut Window, &mut App) -> gpui_kit::AnyElement + 'static {
        let owner = cx.weak_entity();
        let page = self.page.clone();
        let blank = self.blank.clone();
        let menu = self.menu.as_ref().map(|(menu, _)| menu.clone());
        move |command, _, cx| {
            let Some(index) = command.selected_index() else {
                return div().into_any_element();
            };
            let Some(selection) = page.selection(&blank, index) else {
                return div().into_any_element();
            };
            let action_owner = owner.clone();
            let popover_owner = owner.clone();
            let trigger = Button::new("launcher-actions")
                .ghost()
                .small()
                .label("Actions")
                .child(Kbd::label("⌘K"));
            let popover = Popover::new("launcher-menu")
                .anchor(Anchor::BottomRight)
                .appearance(false)
                .overlay_closable(false)
                .trigger(trigger)
                .open(menu.is_some())
                .on_open_change(move |open, window, cx| {
                    _ = popover_owner.update(cx, |launcher, cx| {
                        if *open && launcher.menu.is_none() {
                            launcher.toggle_menu(window, cx);
                        } else if !open && launcher.menu.is_some() {
                            launcher.close_menu(window, cx);
                        }
                    });
                });
            let actions = if let Some(menu) = menu.clone() {
                popover
                    .track_focus(&menu.focus_handle(cx))
                    .content(move |_, _, _| menu.clone())
            } else {
                popover
            };
            h_flex()
                .justify_end()
                .gap_2()
                .px_2()
                .py_1()
                .border_t_1()
                .border_color(cx.theme().border)
                .child(
                    Button::new("launcher-primary")
                        .ghost()
                        .small()
                        .label(selection.primary.label)
                        .child(Kbd::label("↵"))
                        .on_click(move |_, _, cx| {
                            _ = action_owner.update(cx, |launcher, cx| launcher.run(index, cx))
                        }),
                )
                .child(actions)
                .into_any_element()
        }
    }
}

impl EventEmitter<LauncherEvent> for Launcher {}

impl Render for Launcher {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let initial = matches!(*self.page, Page::SearchOnly);
        let query_owner = cx.weak_entity();
        let confirm_owner = cx.weak_entity();
        let mut command = Command::new(&self.command)
            .large()
            .bordered(false)
            .bg(CLEAR_SURFACE)
            .max_h(LAUNCHER_LIST_MAX_HEIGHT)
            .filterable(false)
            .placeholder("Search for apps and commands…")
            .on_query(move |query, _, cx| {
                _ = query_owner.update(cx, |launcher, cx| launcher.set_query(query, cx));
            })
            .on_confirm(move |index, _, cx| {
                _ = confirm_owner.update(cx, |launcher, cx| launcher.run(index, cx));
            })
            .empty(move |command, _, cx| {
                if initial {
                    return div().into_any_element();
                }
                let query = command.query(cx);
                let message = if query.trim().is_empty() {
                    "Nothing found".into()
                } else {
                    format!("Nothing found for “{}”", query.trim())
                };
                Empty::new()
                    .py_5()
                    .header(EmptyHeader::new().title(EmptyTitle::new().text_sm().child(message)))
                    .into_any_element()
            })
            .footer(self.footer(cx));
        for group in self.page.groups(&self.blank) {
            command = command.group(group);
        }

        div()
            .key_context(if initial {
                "IslandcastLauncher IslandcastLauncherInitial"
            } else {
                "IslandcastLauncher"
            })
            .on_action(cx.listener(|launcher, _: &RevealFavorites, _, cx| {
                launcher.page = Rc::new(Page::Blank);
                cx.notify();
            }))
            .on_action(cx.listener(|launcher, _: &CloseLauncher, window, cx| {
                if launcher.menu.is_some() {
                    launcher.close_menu(window, cx);
                } else {
                    cx.emit(LauncherEvent::Dismissed);
                }
            }))
            .on_action(cx.listener(|launcher, _: &ToggleActions, window, cx| {
                launcher.toggle_menu(window, cx);
            }))
            .on_action(cx.listener(|launcher, _: &FavoriteOne, _, cx| launcher.run_favorite(0, cx)))
            .on_action(cx.listener(|launcher, _: &FavoriteTwo, _, cx| launcher.run_favorite(1, cx)))
            .on_action(
                cx.listener(|launcher, _: &FavoriteThree, _, cx| launcher.run_favorite(2, cx)),
            )
            .on_action(
                cx.listener(|launcher, _: &FavoriteFour, _, cx| launcher.run_favorite(3, cx)),
            )
            .child(command)
    }
}
