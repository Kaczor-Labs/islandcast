// Ported from Tinycast (https://github.com/abue-ammar/tinycast), commit
// ea30b309809b1337a7716c4239a28a119d831fc5, Tinycast/Windows/About/AboutView.swift.
// AGPL-3.0-or-later.
//
// Changed in the port: Islandcast's own name, icon, description and links. It has no updater
// or support page, and the footer credits the project the launcher is ported from.

//! The About page: what Islandcast is, its version and where its source lives.

use gpui_kit::base::TestSupportExt;
use gpui_kit::{
    AnyElement, Context, EventEmitter, FontWeight, ScrollHandle, SharedString, Window, div,
    prelude::*, px,
};

use crate::form::{self, metrics, text};
use crate::images::{Images, Weight};
use crate::theme::{self, spacing};

/// Open this address in the browser.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OpenLink(pub &'static str);

struct Link {
    id: &'static str,
    symbol: &'static str,
    title: &'static str,
    detail: &'static str,
    url: &'static str,
}

const LINKS: [Link; 2] = [
    Link {
        id: "about-link-source",
        symbol: "chevron.left.forwardslash.chevron.right",
        title: "Source Code",
        detail: "github.com/Kaczor-Labs/islandcast",
        url: "https://github.com/Kaczor-Labs/islandcast",
    },
    Link {
        id: "about-link-tinycast",
        symbol: "globe",
        title: "Tinycast",
        detail: "github.com/abue-ammar/tinycast",
        url: "https://github.com/abue-ammar/tinycast",
    },
];

pub struct About {
    version: SharedString,
    bundle: Option<String>,
    scroll: ScrollHandle,
    images: Images,
}

impl EventEmitter<OpenLink> for About {}

impl About {
    pub fn new(version: &str, images: Images) -> Self {
        Self {
            version: format!("Version {version}").into(),
            bundle: None,
            scroll: ScrollHandle::new(),
            images,
        }
    }

    pub fn with_bundle_icon(mut self, bundle: Option<String>) -> Self {
        self.bundle = bundle;
        self
    }

    fn hero(&mut self) -> AnyElement {
        let icon = self
            .bundle
            .as_deref()
            .map(|bundle| self.images.file_icon(bundle, 88.0));
        div()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(spacing::XL))
            .py(px(spacing::LG + metrics::ROW_PADDING))
            .children(icon)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(spacing::SM))
                    .child(
                        text("Islandcast", 22.0, theme::text_primary())
                            .font_weight(FontWeight::BOLD),
                    )
                    .child(
                        text(self.version.clone(), 12.0, theme::text_secondary())
                            .px(px(spacing::LG))
                            .py(px(spacing::XS))
                            .rounded_full()
                            .bg(theme::card_fill())
                            .border_1()
                            .border_color(theme::white(0.10)),
                    ),
            )
            .child(text(
                "A Dynamic Island for macOS, with a launcher inside.",
                metrics::TITLE_FONT,
                theme::text_secondary(),
            ))
            .into_any_element()
    }

    fn link_row(&mut self, link: &Link, cx: &mut Context<Self>) -> AnyElement {
        let glyph = self.images.symbol(
            link.symbol,
            13.0,
            Weight::Medium,
            theme::text_primary(),
            metrics::ROW_ICON,
        );
        let arrow = self.images.symbol(
            "arrow.up.right",
            10.0,
            Weight::Semibold,
            theme::text_tertiary(),
            12.0,
        );
        let url = link.url;
        div()
            .id(link.id)
            .flex()
            .items_center()
            .gap(px(spacing::LG))
            .min_h(px(metrics::ROW_MIN_HEIGHT))
            .px(px(metrics::ROW_PADDING))
            .hover(|style| style.bg(theme::row_hover()))
            .on_click(cx.listener(move |_, _, _, cx| cx.emit(OpenLink(url))))
            .child(glyph)
            .child(text(link.title, metrics::TITLE_FONT, theme::text_primary()))
            .child(div().flex_1())
            .child(text(
                link.detail,
                metrics::TITLE_FONT,
                theme::text_tertiary(),
            ))
            .child(arrow)
            .test_support()
            .into_any_element()
    }
}

impl Render for About {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let links = LINKS.iter().map(|link| self.link_row(link, cx)).collect();
        let hero = self.hero();
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(div().flex_1().min_h_0().child(form::page(
                "settings-about",
                &self.scroll,
                vec![
                    form::section(None, vec![hero]),
                    form::section(Some("Links"), links),
                ],
            )))
            // Outside the page, so the line stays pinned to the bottom edge.
            .child(
                div()
                    .flex()
                    .flex_none()
                    .justify_center()
                    .pb(px(metrics::PAGE_PADDING))
                    .child(text(
                        "Released under AGPL-3.0-or-later · Launcher and Settings ported from Tinycast",
                        10.0,
                        theme::text_tertiary(),
                    )),
            )
    }
}
