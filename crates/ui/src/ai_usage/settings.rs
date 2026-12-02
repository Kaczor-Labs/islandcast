//! The AI Usage page in Settings: the accounts the island's Agents page shows.

use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::select::SelectState;
use gpui_kit::component::{IndexPath, Sizable};
use gpui_kit::{
    AnyElement, Context, ElementId, Entity, EventEmitter, ScrollHandle, SharedString, Window, div,
    prelude::*, px,
};
use islandcast_core::ai_usage::{Account, Provider, Uuid};

use crate::form::{self, Row, metrics};
use crate::theme;

/// A change the page asks for; the app saves it and hands the new list back.
#[derive(Clone, Debug, PartialEq)]
pub enum Change {
    Add(Account),
    Remove(Uuid),
    Pin(Uuid, bool),
}

pub struct AccountsSettings {
    accounts: Vec<Account>,
    note: Option<String>,
    provider: Entity<SelectState<Vec<SharedString>>>,
    label: Entity<InputState>,
    binary: Entity<InputState>,
    profile: Entity<InputState>,
    scroll: ScrollHandle,
}

impl EventEmitter<Change> for AccountsSettings {}

const FIELD_WIDTH: f32 = metrics::FIELD_WIDTH * 2.0;

impl AccountsSettings {
    pub fn new(accounts: Vec<Account>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let titles = Provider::ALL
            .map(|provider| SharedString::from(provider.title()))
            .to_vec();
        let provider = cx.new(|cx| SelectState::new(titles, Some(IndexPath::new(1)), window, cx));
        cx.observe(&provider, |_, _, cx| cx.notify()).detach();
        let field = |placeholder: &str, window: &mut Window, cx: &mut Context<Self>| {
            let placeholder = placeholder.to_owned();
            cx.new(|cx| InputState::new(window, cx).placeholder(placeholder))
        };
        Self {
            accounts,
            note: None,
            provider,
            label: field("Work", window, cx),
            binary: field("Found in PATH", window, cx),
            profile: field("~/.claude-work", window, cx),
            scroll: ScrollHandle::new(),
        }
    }

    pub fn set_accounts(&mut self, accounts: Vec<Account>, cx: &mut Context<Self>) {
        self.accounts = accounts;
        cx.notify();
    }

    /// A problem with the saved list, shown above it.
    pub fn set_note(&mut self, note: Option<String>, cx: &mut Context<Self>) {
        self.note = note;
        cx.notify();
    }

    fn provider(&self, cx: &Context<Self>) -> Provider {
        self.provider
            .read(cx)
            .selected_index(cx)
            .and_then(|index| Provider::ALL.get(index.row).copied())
            .unwrap_or(Provider::Claude)
    }

    fn add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let value = |input: &Entity<InputState>, cx: &Context<Self>| input.read(cx).value();
        let account = Account::new(
            self.provider(cx),
            &value(&self.label, cx),
            &value(&self.binary, cx),
            &value(&self.profile, cx),
        );
        for input in [&self.label, &self.binary, &self.profile] {
            input.update(cx, |input, cx| input.set_value("", window, cx));
        }
        cx.emit(Change::Add(account));
    }

    fn field(input: &Entity<InputState>, id: &'static str, title: &'static str) -> AnyElement {
        Input::new(input)
            .id(id)
            .aria_label(title)
            .small()
            .w(px(FIELD_WIDTH))
            .into_any_element()
    }
}

impl Render for AccountsSettings {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let provider = self.provider(cx);
        let mut add = vec![
            Row::new("Provider")
                .trailing(form::popup(
                    &self.provider,
                    "ai-usage-provider",
                    "Provider",
                    FIELD_WIDTH,
                    true,
                ))
                .build(),
            Row::new("Name")
                .subtitle("Shown on the card. Blank uses the provider's name.")
                .trailing(Self::field(&self.label, "ai-usage-label", "Name"))
                .build(),
            Row::new("Binary")
                .subtitle(format!(
                    "A name or a path. Blank uses `{}`.",
                    provider.default_binary_name()
                ))
                .trailing(Self::field(&self.binary, "ai-usage-binary", "Binary"))
                .build(),
        ];
        if let Some(variable) = provider.profile_env() {
            add.push(
                Row::new("Profile folder")
                    .subtitle(format!("Passed as {variable}. Blank uses the default."))
                    .trailing(Self::field(
                        &self.profile,
                        "ai-usage-profile",
                        "Profile folder",
                    ))
                    .build(),
            );
        }
        let this = cx.weak_entity();
        add.push(form::button_row(
            "ai-usage-add",
            "Add Account",
            true,
            move |window, cx| {
                this.update(cx, |page, cx| page.add(window, cx)).ok();
            },
        ));

        let rows = self
            .accounts
            .iter()
            .map(|account| {
                let id = account.id;
                let mut subtitle = vec![account.provider.title().to_owned()];
                subtitle.extend(account.binary.clone());
                subtitle.extend(account.profile.clone());
                let pin = {
                    let this = cx.weak_entity();
                    form::switch(
                        ElementId::Name(format!("ai-usage-pin-{id}").into()),
                        format!("Pin {}", account.label),
                        account.pinned,
                        move |pinned, _, cx| {
                            this.update(cx, |_, cx| cx.emit(Change::Pin(id, pinned)))
                                .ok();
                        },
                    )
                };
                let this = cx.weak_entity();
                let remove = Button::new(ElementId::Name(format!("ai-usage-remove-{id}").into()))
                    .label("Remove")
                    .small()
                    .ghost()
                    .on_click(move |_, _, cx| {
                        this.update(cx, |_, cx| cx.emit(Change::Remove(id))).ok();
                    });
                Row::new(account.label.clone())
                    .subtitle(subtitle.join(" · "))
                    .trailing(form::text(
                        "Pinned",
                        metrics::SUBTITLE_FONT,
                        theme::text_secondary(),
                    ))
                    .trailing(pin)
                    .trailing(remove)
                    .build()
            })
            .collect::<Vec<_>>();
        let mut sections = Vec::new();
        if let Some(note) = &self.note {
            sections.push(form::section(None, vec![Row::new(note.clone()).build()]));
        }
        sections.push(if rows.is_empty() {
            form::section(
                Some("Accounts"),
                vec![
                    Row::new("No accounts yet")
                        .subtitle("Add one below. The island's Agents page shows a card for each.")
                        .build(),
                ],
            )
        } else {
            form::section(Some("Accounts"), rows)
        });
        sections.push(form::section(Some("Add Account"), add));
        sections.push(
            div()
                .px(px(metrics::ROW_PADDING))
                .child(form::text(
                    "Islandcast reads quotas only when the Agents page opens or you press Refresh.",
                    metrics::SUBTITLE_FONT,
                    theme::text_tertiary(),
                ))
                .into_any_element(),
        );
        form::page("settings-ai-usage", &self.scroll, sections)
    }
}
