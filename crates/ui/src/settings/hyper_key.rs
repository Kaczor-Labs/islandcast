// Ported from Tinycast ea30b309809b1337a7716c4239a28a119d831fc5 (AGPL-3.0-or-later):
// Tinycast/Features/HotKeys/Settings/{HyperKeySettingsSection,HyperKeyDiagnosticsSection}.swift.

//! The Hyper Key and its on-demand diagnostics in General.

use gpui_kit::component::button::Button;
use gpui_kit::component::select::{SelectEvent, SelectState};
use gpui_kit::component::{ActiveTheme, IndexPath, Sizable};
use gpui_kit::{
    AnyElement, App, Context, Entity, FontWeight, Hsla, SharedString, Subscription, Window, div,
    prelude::*, px,
};
use islandcast_core::hyper_key::{
    Diagnostics, PhysicalKey, Preferences, QuickPress, SecureInput, Severity, Status, Takeover,
};

use super::general::{Change as GeneralChange, General};
use crate::form::{self, Row, metrics, text};
use crate::theme::{self, spacing};

/// The app's current configuration and the diagnostic snapshot it last requested.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Snapshot {
    pub preferences: Preferences,
    pub status: Status,
    pub takeover: Option<Takeover>,
    pub diagnostics: Option<Diagnostics>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    SelectKey(PhysicalKey),
    QuickPress(QuickPress),
    IncludeShift(bool),
    SecureInputCompatibility(bool),
    Inspect(bool),
    Restart,
    GrantAccess,
    OpenInputMonitoring,
    OpenKeyboardSettings,
}

pub(super) struct Section {
    pub(super) snapshot: Snapshot,
    key: Entity<SelectState<Vec<SharedString>>>,
    quick_press: Entity<SelectState<Vec<SharedString>>>,
    _subscriptions: [Subscription; 2],
}

impl Section {
    pub(super) fn new(window: &mut Window, cx: &mut Context<General>) -> Self {
        let (key, selected_key) = picker(
            PhysicalKey::ALL.map(|key| (key, key.title())),
            Change::SelectKey,
            window,
            cx,
        );
        let (quick_press, selected_press) = picker(
            QuickPress::ALL.map(|mode| (mode, mode.title())),
            Change::QuickPress,
            window,
            cx,
        );
        Self {
            snapshot: Snapshot::default(),
            key,
            quick_press,
            _subscriptions: [selected_key, selected_press],
        }
    }

    pub(super) fn set_snapshot(
        &mut self,
        snapshot: Snapshot,
        window: &mut Window,
        cx: &mut Context<General>,
    ) {
        if self.snapshot.preferences.key != snapshot.preferences.key {
            select_value(
                &self.key,
                &PhysicalKey::ALL,
                snapshot.preferences.key,
                window,
                cx,
            );
        }
        if self.snapshot.preferences.quick_press != snapshot.preferences.quick_press {
            select_value(
                &self.quick_press,
                &QuickPress::ALL,
                snapshot.preferences.quick_press,
                window,
                cx,
            );
        }
        if self.snapshot != snapshot {
            self.snapshot = snapshot;
            cx.notify();
        }
    }

    pub(super) fn render(&self, cx: &mut Context<General>) -> impl Iterator<Item = AnyElement> {
        let prefs = self.snapshot.preferences;
        let key_title = prefs.key.title();
        let glyphs = if prefs.includes_shift {
            "⌃⌥⇧⌘"
        } else {
            "⌃⌥⌘"
        };
        let configured = prefs.key != PhysicalKey::None;
        let subtitle = if configured {
            format!("{key_title} sends {glyphs}, shown as ✦ in shortcuts.")
        } else {
            format!("Use one key to hold {glyphs} together.")
        };
        let key_row = Row::new("Hyper Key")
            .subtitle(subtitle)
            .trailing(select(&self.key, "hyper-key", "Hyper Key"))
            .build();
        let mut rows = vec![key_row];
        let diagnostics = self.snapshot.diagnostics.as_ref().filter(|_| configured);
        if configured {
            rows.push(self.status_row(diagnostics.is_some(), cx));
        }
        if prefs.key == PhysicalKey::CapsLock {
            rows.push(
                Row::new("Quick Press")
                    .subtitle(format!(
                        "When you press and release {key_title} on its own."
                    ))
                    .trailing(select(
                        &self.quick_press,
                        "hyper-quick-press",
                        "Quick Press",
                    ))
                    .build(),
            );
        }
        // Flipping it re-points recorded chords, so it needs a chord to mean.
        rows.push(form::gated(
            configured,
            Row::new("Include Shift (⇧)")
                .trailing(
                    toggle(
                        "hyper-include-shift",
                        "Include Shift (⇧)",
                        prefs.includes_shift,
                        Change::IncludeShift,
                        cx,
                    )
                    .disabled(!configured),
                )
                .build(),
        ));
        if prefs.key == PhysicalKey::CapsLock {
            rows.push(wrapped_row(
                "Secure Input Compatibility",
                Some(("Islandcast's Hyper shortcuts also work in password fields and secure terminals, where Right Control (⌃) with the same key triggers them. While on, Right Control (⌃) acts as the Hyper Key too.".into(), 4)),
                toggle("hyper-secure-input", "Secure Input Compatibility",
                    prefs.secure_input_compatibility, Change::SecureInputCompatibility, cx),
                false,
            ));
        }
        let section = form::section(Some("Hyper Key"), rows);
        std::iter::once(section)
            .chain(diagnostics.map(|snapshot| diagnostics_section(snapshot, cx)))
    }

    fn status_row(&self, expanded: bool, cx: &mut Context<General>) -> AnyElement {
        let status = &self.snapshot.status;
        let (title, detail, tone) = if let Some(takeover) = &self.snapshot.takeover
            && *status == Status::Active
        {
            let names = joined(&takeover.keyboards, "and");
            let mut detail = format!("Another app now remaps Caps Lock on {names}.");
            if !takeover.likely_apps.is_empty() {
                detail.push_str(&format!(
                    " Probably {}.",
                    joined(&takeover.likely_apps, "or")
                ));
            }
            ("Taken Over", Some(detail), Tone::Invalid)
        } else {
            status_text(status, self.snapshot.preferences)
        };
        let action = match status {
            Status::NeedsAccessibility | Status::TapRefused => {
                Some(("hyper-grant-access", "Grant Access…", Change::GrantAccess))
            }
            Status::TapRefusedWithoutInputMonitoring => Some((
                "hyper-open-input-monitoring",
                "Input Monitoring…",
                Change::OpenInputMonitoring,
            )),
            Status::TapInactive | Status::RemapUnavailable => {
                Some(("hyper-retry", "Retry", Change::Restart))
            }
            _ => None,
        };
        let controls = div()
            .flex()
            .items_center()
            .gap(px(spacing::SM))
            .child(dot(tone.color(cx)))
            .child(text(title, metrics::TITLE_FONT, theme::text_secondary()))
            .children(action.map(|(id, label, change)| button(id, label, change, cx)))
            .child(button(
                "hyper-diagnostics",
                if expanded {
                    "Hide Diagnostics"
                } else {
                    "Diagnostics…"
                },
                Change::Inspect(!expanded),
                cx,
            ));
        wrapped_row("Status", detail.map(|detail| (detail, 3)), controls, false)
    }
}

/// The Status row's title, detail line and colour for a runtime status.
fn status_text(status: &Status, preferences: Preferences) -> (&'static str, Option<String>, Tone) {
    match status {
        Status::Off => ("Off", None, Tone::Invalid),
        Status::Active => ("Active", None, Tone::Valid),
        Status::NeedsAccessibility => (
            "Needs Accessibility",
            Some(
                "Turn on Islandcast in Accessibility. If it is already on, macOS may hold the grant \
                 for an older copy. To replace it, remove Islandcast with −, then add this one."
                    .to_owned(),
            ),
            Tone::Warning,
        ),
        Status::TapRefused => (
            "Key Tap Refused",
            Some(
                "Accessibility is on, but macOS refused the keyboard tap. Try removing Islandcast \
                 from Accessibility with −, then adding it again."
                    .to_owned(),
            ),
            Tone::Warning,
        ),
        Status::TapRefusedWithoutInputMonitoring => (
            "Key Tap Refused",
            Some(
                "macOS refused the keyboard tap and Input Monitoring is off. Try enabling it, then reopen Islandcast."
                    .to_owned(),
            ),
            Tone::Warning,
        ),
        Status::TapInactive => (
            "Key Tap Inactive",
            Some("The keyboard tap stopped or could not start. Try restarting it.".to_owned()),
            Tone::Warning,
        ),
        Status::SecureInput if preferences.secure_compatible() => (
            "Secure Input On",
            Some("Try Right Control in place of Hyper in the launcher shortcut.".to_owned()),
            Tone::Warning,
        ),
        Status::SecureInput => (
            "Secure Input On",
            Some("Close the app using Secure Input to restore Hyper shortcuts.".to_owned()),
            Tone::Warning,
        ),
        Status::Blocked(app) => (
            "Blocked",
            Some(format!(
                "{app} runs its own Hyper Key. Quit it to use this one."
            )),
            Tone::Invalid,
        ),
        Status::RemapUnavailable => (
            "Unavailable",
            Some("Islandcast could not apply the keyboard remap.".to_owned()),
            Tone::Invalid,
        ),
        Status::Paused => (
            "Paused",
            Some("The key works normally during sleep, screen lock or user switching.".to_owned()),
            Tone::Warning,
        ),
    }
}

fn picker<T: Copy + 'static, const N: usize>(
    options: [(T, &'static str); N],
    change: fn(T) -> Change,
    window: &mut Window,
    cx: &mut Context<General>,
) -> (Entity<SelectState<Vec<SharedString>>>, Subscription) {
    let labels: Vec<SharedString> = options.iter().map(|(_, label)| (*label).into()).collect();
    let state = cx.new(|cx| SelectState::new(labels, Some(IndexPath::new(0)), window, cx));
    let picked = cx.subscribe(
        &state,
        move |_, _, event: &SelectEvent<Vec<SharedString>>, cx| {
            if let SelectEvent::Confirm(Some(title)) = event
                && let Some((value, _)) = options.iter().find(|(_, label)| *label == title.as_ref())
            {
                cx.emit(GeneralChange::HyperKey(change(*value)));
            }
        },
    );
    (state, picked)
}

fn select_value<T: PartialEq>(
    select: &Entity<SelectState<Vec<SharedString>>>,
    values: &[T],
    value: T,
    window: &mut Window,
    cx: &mut Context<General>,
) {
    if let Some(index) = values.iter().position(|candidate| *candidate == value) {
        select.update(cx, |select, cx| {
            select.set_selected_index(Some(IndexPath::new(index)), window, cx)
        });
    }
}

fn select(
    state: &Entity<SelectState<Vec<SharedString>>>,
    id: &'static str,
    label: &'static str,
) -> impl IntoElement {
    form::popup(
        state,
        id,
        label,
        metrics::FIELD_WIDTH + 2.0 * metrics::ROW_ICON,
        true,
    )
}

fn toggle(
    id: &'static str,
    label: &'static str,
    checked: bool,
    change: fn(bool) -> Change,
    cx: &mut Context<General>,
) -> form::Toggle {
    let this = cx.weak_entity();
    form::switch(id, label, checked, move |checked, _, cx| {
        this.update(cx, |_, cx| {
            cx.emit(GeneralChange::HyperKey(change(checked)))
        })
        .ok();
    })
}

fn button(
    id: &'static str,
    title: &'static str,
    change: Change,
    cx: &mut Context<General>,
) -> Button {
    let this = cx.weak_entity();
    Button::new(id)
        .label(title)
        .small()
        .outline()
        .on_click(move |_, _, cx| {
            this.update(cx, |_, cx| cx.emit(GeneralChange::HyperKey(change)))
                .ok();
        })
}

fn wrapped_row(
    title: &'static str,
    subtitle: Option<(String, usize)>,
    trailing: impl IntoElement,
    top: bool,
) -> AnyElement {
    let label = div()
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .gap(px(spacing::XXS))
        .child(form::row_title(title))
        .children(subtitle.map(|(subtitle, lines)| {
            text(subtitle, metrics::SUBTITLE_FONT, theme::text_secondary())
                .whitespace_normal()
                .line_clamp(lines)
        }));
    div()
        .flex()
        .when(top, |row| row.items_start())
        .when(!top, |row| row.items_center())
        .gap(px(spacing::LG))
        .px(px(metrics::ROW_PADDING))
        .py(px(spacing::MD))
        .min_h(px(metrics::ROW_MIN_HEIGHT))
        .child(label)
        .child(div().flex_none().child(trailing))
        .into_any_element()
}

fn diagnostics_section(snapshot: &Diagnostics, cx: &mut Context<General>) -> AnyElement {
    let yes_no = |flag| value(if flag { "Yes" } else { "No" }, Tone::result(flag), cx);
    let optional =
        |flag: Option<bool>| flag.map_or_else(|| value("N/A", Tone::Neutral, cx), yes_no);
    let active = snapshot.active_key.is_some();
    let mut rows = vec![
        Row::new("Active").trailing(yes_no(active)).build(),
        Row::new("Active Key")
            .trailing(value(
                snapshot.active_key.map_or("None", PhysicalKey::title),
                Tone::result(active),
                cx,
            ))
            .build(),
        Row::new("Accessibility")
            .trailing(yes_no(snapshot.accessibility_granted))
            .build(),
        wrapped_row(
            "Input Monitoring",
            Some(("Allows Quick Press with Universal Control.".into(), 2)),
            yes_no(snapshot.input_monitoring_granted),
            false,
        ),
        Row::new("Event Tap")
            .trailing(optional(snapshot.event_tap_enabled))
            .build(),
        Row::new("Run Loop Source")
            .trailing(optional(snapshot.run_loop_source_valid))
            .build(),
    ];
    if let Some(secure_input) = &snapshot.secure_input {
        let compatible = snapshot.secure_input_compatibility_active;
        rows.push(wrapped_row(
            "Secure Input",
            Some((secure_description(secure_input, compatible), 4)),
            value("Active", Tone::result(compatible), cx),
            false,
        ));
    }
    if active {
        rows.push(wrapped_row(
            "Remapped Keyboards",
            None,
            list(
                snapshot
                    .remapped_keyboards
                    .iter()
                    .cloned()
                    .map(|name| (name, Tone::Valid)),
                Some(Tone::Neutral),
                cx,
            ),
            true,
        ));
    }
    rows.push(wrapped_row(
        "Conflicting Apps",
        Some(("Apps running now that also remap keys.".into(), 1)),
        list(
            snapshot.conflicting_apps.iter().map(|app| {
                (
                    app.name.clone(),
                    if app.severity == Severity::Blocking {
                        Tone::Invalid
                    } else {
                        Tone::Warning
                    },
                )
            }),
            Some(Tone::Valid),
            cx,
        ),
        true,
    ));
    if let Some(takeover) = &snapshot.takeover {
        rows.push(wrapped_row(
            "Remapped by Another App",
            Some((
                "Caps Lock goes elsewhere on these keyboards, so another app's Hyper Key runs."
                    .into(),
                2,
            )),
            list(
                takeover
                    .keyboards
                    .iter()
                    .cloned()
                    .map(|name| (name, Tone::Invalid)),
                None,
                cx,
            ),
            true,
        ));
    }
    rows.push(wrapped_row(
        "Apps Changing Keys",
        Some((
            "Other apps that rewrite keystrokes. A slow one delays all typing.".into(),
            2,
        )),
        list(
            snapshot.keyboard_taps.iter().map(|tap| {
                if tap.is_slow {
                    (format!("{}, slow", tap.app_name), Tone::Invalid)
                } else {
                    (tap.app_name.clone(), Tone::Neutral)
                }
            }),
            Some(Tone::Valid),
            cx,
        ),
        true,
    ));
    let keyboards = &snapshot.karabiner_virtual_keyboards;
    let detail = if keyboards.is_empty() {
        "No Karabiner keyboard found.".into()
    } else {
        format!("Karabiner keyboards: {}", keyboards.join(", "))
    };
    rows.push(wrapped_row(
        "Karabiner Conflict",
        Some((detail, 2)),
        value(
            if snapshot.karabiner_conflict {
                "Detected"
            } else {
                "None"
            },
            Tone::result(!snapshot.karabiner_conflict),
            cx,
        ),
        false,
    ));
    if !snapshot.caps_lock_mapping_conflicts.is_empty() {
        let controls = div()
            .flex()
            .flex_col()
            .items_end()
            .gap(px(spacing::XS))
            .child(list(
                snapshot
                    .caps_lock_mapping_conflicts
                    .iter()
                    .cloned()
                    .map(|name| (name, Tone::Invalid)),
                None,
                cx,
            ))
            .child(button(
                "hyper-keyboard-settings",
                "Open Keyboard Settings…",
                Change::OpenKeyboardSettings,
                cx,
            ));
        rows.push(wrapped_row(
            "Caps Lock Mapping Conflicts",
            Some((
                "Modifier Keys in System Settings remaps Caps Lock, which blocks the Hyper Key."
                    .into(),
                2,
            )),
            controls,
            true,
        ));
    }
    div()
        .flex()
        .flex_col()
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .px(px(metrics::ROW_PADDING))
                .pb(px(metrics::HEADER_BOTTOM))
                .child(
                    text(
                        "Hyper Key Diagnostics",
                        metrics::HEADER_FONT,
                        theme::text_primary(),
                    )
                    .font_weight(FontWeight::SEMIBOLD),
                )
                .child(
                    div()
                        .flex()
                        .gap(px(spacing::SM))
                        .child(button(
                            "hyper-restart",
                            "Restart Hyper Key",
                            Change::Restart,
                            cx,
                        ))
                        .child(button(
                            "hyper-refresh",
                            "Refresh",
                            Change::Inspect(true),
                            cx,
                        )),
                ),
        )
        .child(form::section(None, rows))
        .into_any_element()
}

#[derive(Clone, Copy)]
enum Tone {
    Valid,
    Invalid,
    Warning,
    Neutral,
}

impl Tone {
    fn result(valid: bool) -> Self {
        if valid { Self::Valid } else { Self::Invalid }
    }

    fn color(self, cx: &App) -> Hsla {
        match self {
            Self::Valid => cx.theme().success,
            Self::Invalid => theme::destructive(),
            Self::Warning => cx.theme().warning,
            Self::Neutral => theme::text_secondary(),
        }
    }
}

fn dot(color: Hsla) -> gpui_kit::Div {
    div()
        .size(px(spacing::MD))
        .flex_none()
        .rounded_full()
        .bg(color)
}

fn value(label: impl Into<SharedString>, tone: Tone, cx: &App) -> AnyElement {
    let color = tone.color(cx);
    div()
        .flex()
        .items_center()
        .gap(px(spacing::SM))
        .child(text(label, metrics::TITLE_FONT, color))
        .child(dot(color))
        .into_any_element()
}

fn list(items: impl Iterator<Item = (String, Tone)>, empty: Option<Tone>, cx: &App) -> AnyElement {
    let mut items = items.peekable();
    let fallback = empty.filter(|_| items.peek().is_none());
    div()
        .flex()
        .flex_col()
        .items_end()
        .gap(px(spacing::XS))
        .children(items.map(|(label, tone)| value(label, tone, cx)))
        .children(fallback.map(|tone| value("None", tone, cx)))
        .into_any_element()
}

fn secure_description(input: &SecureInput, compatible: bool) -> String {
    let mut message = if compatible {
        "Islandcast's Hyper shortcuts use Right Control while Secure Input is on."
    } else {
        "Key presses can't reach the Hyper Key while Secure Input is on."
    }
    .to_owned();
    if !input.likely_owners.is_empty() {
        message.push_str(&format!(
            " Probably {}.",
            joined(&input.likely_owners, "or")
        ));
    }
    if let Some(owner) = &input.reported_owner {
        message.push_str(&format!(" macOS names {owner}, which isn't always right."));
    }
    if !compatible {
        message.push_str(if input.owner_is_login_window {
            " Logging out and back in turns off Secure Input."
        } else {
            " Closing that app turns off Secure Input."
        });
    }
    message
}

fn joined(items: &[String], conjunction: &str) -> String {
    match items {
        [first, second] => format!("{first} {conjunction} {second}"),
        [first @ .., last] if !first.is_empty() => {
            format!("{}, {conjunction} {last}", first.join(", "))
        }
        _ => items.join(""),
    }
}

#[cfg(test)]
mod tests {
    use islandcast_core::hyper_key::{PhysicalKey, Preferences, Status};

    use super::status_text;

    #[test]
    fn a_tap_that_cannot_start_says_what_to_do_when_access_already_looks_granted() {
        let preferences = Preferences::default();
        for status in [Status::NeedsAccessibility, Status::TapRefused] {
            let (title, detail, _) = status_text(&status, preferences);
            let detail = detail.unwrap_or_default();
            assert!(
                detail.contains("Accessibility")
                    && (detail.contains("remove") || detail.contains("removing")),
                "{title}: {detail:?}"
            );
        }
        assert_ne!(
            status_text(&Status::TapRefused, preferences).0,
            status_text(&Status::NeedsAccessibility, preferences).0
        );
    }

    #[test]
    fn status_explains_tap_remap_and_secure_input_failures() {
        let preferences = Preferences::default();
        let compatible = Preferences {
            key: PhysicalKey::CapsLock,
            secure_input_compatibility: true,
            ..preferences
        };
        for (status, prefs, title, guidance) in [
            (
                Status::TapRefusedWithoutInputMonitoring,
                preferences,
                "Key Tap Refused",
                "Input Monitoring is off",
            ),
            (
                Status::TapInactive,
                preferences,
                "Key Tap Inactive",
                "Try restarting it",
            ),
            (
                Status::SecureInput,
                preferences,
                "Secure Input On",
                "Close the app using Secure Input",
            ),
            (
                Status::SecureInput,
                compatible,
                "Secure Input On",
                "Right Control in place of Hyper in the launcher shortcut",
            ),
            (
                Status::RemapUnavailable,
                preferences,
                "Unavailable",
                "could not apply the keyboard remap",
            ),
        ] {
            let (actual_title, detail, _) = status_text(&status, prefs);
            assert_eq!(actual_title, title, "{status:?}");
            assert!(
                detail
                    .as_deref()
                    .is_some_and(|detail| detail.contains(guidance)),
                "{status:?}: {detail:?}"
            );
        }
    }
}
