// Ported from Tinycast, Tinycast/Features/{Quicklinks/UI/QuicklinkCoordinator,Snippets/UI/SnippetCoordinator}.swift,
// ea30b309809b1337a7716c4239a28a119d831fc5, AGPL-3.0-or-later.

use std::{rc::Rc, time::Duration};

use gpui_kit::{App, AppContext, div, prelude::*, px};
use islandcast_core::text_items::{
    placeholders::{Arguments, TextContext},
    quicklinks::{
        self, Attempt, Handler, Launch, LinkPlatform as _, OpenError, OpenRequest, Source,
    },
    snippets::{self, Insertion, KeywordMatch},
};
use islandcast_mac::text_items::{
    Clock, MacLinks, TextTarget, accessibility_granted, clipboard_text, request_accessibility,
};
use islandcast_ui::text_items::{ItemAction, Screen};

use super::{Confirmation, ReturnTo, Runtime, epoch};

pub(super) enum LinkSource {
    Root(String),
    Browser,
    Shortcut,
}

const ACCESSIBILITY: &str = "Allow Islandcast to use Accessibility in System Settings.";

pub(super) enum Pending {
    Link(LinkRun),
    Snippet(SnippetRun),
}

impl Pending {
    pub(super) fn is_link(&self, id: &quicklinks::Id) -> bool {
        matches!(self, Self::Link(run) if run.id == *id)
    }
}

pub(super) struct LinkRun {
    generation: u64,
    id: quicklinks::Id,
    source: LinkSource,
    handler: Handler,
    capture: Captured,
    arguments: Arguments,
    selection_tried: bool,
}

pub(super) struct SnippetRun {
    generation: u64,
    id: snippets::Id,
    snapshot: Rc<snippets::Snapshot>,
    capture: Captured,
    arguments: Arguments,
    matched: Option<KeywordMatch>,
    copy: bool,
    prompted: bool,
}

struct Captured {
    context: TextContext,
    clock: Clock,
    target: Option<TextTarget>,
}

impl Captured {
    fn new(target: Option<TextTarget>, history: &[String]) -> Self {
        Self {
            context: TextContext::new(clipboard_text(), history, String::new()),
            clock: Clock::capture(),
            target,
        }
    }

    fn read_selection(&mut self) {
        self.context.selection = self
            .target
            .as_ref()
            .and_then(|target| target.selection().ok())
            .flatten()
            .unwrap_or_default();
    }
}

impl Runtime {
    fn next_generation(&self) -> u64 {
        self.pending.take();
        self.confirmation.take();
        let generation = self.generation.get().wrapping_add(1);
        self.generation.set(generation);
        generation
    }

    pub(super) fn start_link(
        self: &Rc<Self>,
        id: quicklinks::Id,
        source: LinkSource,
        handler: Handler,
        cx: &mut App,
    ) {
        self.start_link_with_arguments(id, source, handler, Arguments::new(), cx);
    }

    pub(super) fn start_link_with_arguments(
        self: &Rc<Self>,
        id: quicklinks::Id,
        source: LinkSource,
        handler: Handler,
        arguments: Arguments,
        cx: &mut App,
    ) {
        let target = if matches!(source, LinkSource::Shortcut)
            && self
                .island()
                .is_none_or(|island| !island.launcher.is_visible())
        {
            TextTarget::frontmost().ok()
        } else {
            self.current_target()
        };
        let history = crate::clipboard::recent_text_for_expansion();
        self.advance_link(
            LinkRun {
                generation: self.next_generation(),
                id,
                source,
                handler,
                capture: Captured::new(target, &history),
                arguments,
                selection_tried: false,
            },
            cx,
        );
    }

    fn advance_link(self: &Rc<Self>, mut run: LinkRun, cx: &mut App) {
        if self.generation.get() != run.generation {
            return;
        }
        let source = match &run.source {
            LinkSource::Root(query) => Source::Root {
                query,
                now: epoch(),
            },
            LinkSource::Browser => Source::Browser,
            LinkSource::Shortcut => Source::Shortcut,
        };
        let (result, details) = {
            let mut store = self.links.borrow_mut();
            let Ok(store) = store.as_mut() else { return };
            let attempt = Attempt {
                source,
                handler: run.handler,
                arguments: &run.arguments,
                context: &run.capture.context,
                home: &self.home,
            };
            let result = if run.selection_tried {
                quicklinks::request_open_after_selection(
                    store,
                    &run.id,
                    &attempt,
                    &run.capture.clock,
                )
            } else {
                quicklinks::request_open(store, &run.id, &attempt, &run.capture.clock)
            };
            let details = if matches!(&result, Ok(Launch::Arguments { .. })) {
                store
                    .find(&run.id)
                    .ok()
                    .map(|row| (row.draft.name.clone(), row.template().arguments()))
            } else {
                None
            };
            (result, details)
        };

        match result {
            Ok(Launch::Arguments { missing, handler }) => {
                let (title, mut fields) =
                    details.unwrap_or_else(|| ("Open Quicklink".into(), missing.clone()));
                if matches!(run.source, LinkSource::Shortcut)
                    && !run.capture.context.selection.is_empty()
                {
                    fields = missing;
                }
                run.handler = handler;
                let values = run.arguments.clone();
                self.pending.replace(Some(Pending::Link(run)));
                self.present(
                    Screen::Arguments(title, fields, values, "Open Quicklink"),
                    cx,
                );
            }
            Ok(Launch::SelectionRequired) => {
                run.capture.read_selection();
                run.selection_tried = true;
                if !run.capture.context.selection.is_empty() || run.capture.target.is_none() {
                    self.advance_link(run, cx);
                    return;
                }
                let runtime = self.clone();
                cx.spawn(async move |cx| {
                    let executor = cx.background_executor().clone();
                    if let Some(target) = run.capture.target.as_ref() {
                        run.capture.context.selection = target
                            .selection_with_copy(async |delay| {
                                executor.timer(delay).await;
                                runtime.generation.get() == run.generation
                            })
                            .await
                            .ok()
                            .flatten()
                            .unwrap_or_default();
                    }
                    cx.update(|cx| runtime.advance_link(run, cx));
                })
                .detach();
            }
            Ok(Launch::Internal(route)) => self.internal(&route, cx),
            Ok(Launch::Open(request)) => self.open_link(request, cx),
            // Tinycast/Features/Quicklinks/UI/QuicklinkCoordinator.swift:204-209.
            Err(OpenError::MissingSelection) if !accessibility_granted() => {
                self.error(ACCESSIBILITY, cx);
            }
            Err(error) => self.error(error, cx),
        }
    }

    pub(super) fn open_link(self: &Rc<Self>, request: OpenRequest, cx: &mut App) {
        let needs_new_window = self.library.read(cx).new_window;
        // The launcher goes before the handoff, so a slow app or mount never sits under it; a
        // failure is presented afterwards
        // (Tinycast/Features/Quicklinks/UI/QuicklinkCoordinator.swift:223-239).
        self.hide(cx);
        let (send, receive) = async_channel::bounded(1);
        MacLinks::open_with_window(&request, needs_new_window, move |result| {
            let _ = send.try_send(result);
        });
        let generation = self.generation.get();
        let runtime = self.clone();
        cx.spawn(async move |cx| {
            let Ok(result) = receive.recv().await else {
                return;
            };
            cx.update(|cx| {
                if runtime.generation.get() != generation {
                    return;
                }
                match result {
                    Ok(()) => runtime.publish(cx),
                    Err(OpenError::MissingHandler(_)) => runtime.ask(
                        Confirmation::DefaultHandler(request.use_default_handler()),
                        "Application Not Found",
                        "The configured application is no longer installed.",
                        "Open with Default App",
                        cx,
                    ),
                    Err(error) => runtime.error(error, cx),
                }
            });
        })
        .detach();
    }

    pub(super) fn start_snippet(
        self: &Rc<Self>,
        id: snippets::Id,
        action: ItemAction,
        automatic: Option<(KeywordMatch, TextTarget)>,
        cx: &mut App,
    ) {
        if self.snippets_enabled() == islandcast_core::text_items::Enabled::Off {
            return;
        }
        if automatic
            .as_ref()
            .is_some_and(|(matched, _)| !self.keywords.borrow().is_current(matched))
        {
            return;
        }
        if automatic.is_some() && self.pending.borrow().is_some() {
            return;
        }
        let copy = matches!(action, ItemAction::Copy)
            || matches!(action, ItemAction::Open) && self.library.read(cx).copy_by_default;
        let (matched, target) = match automatic {
            Some((matched, target)) => {
                self.return_to.set(ReturnTo::External);
                (Some(matched), Some(target))
            }
            None => (None, self.current_target()),
        };
        if !copy && target.is_none() {
            // A paste asks for the grant it needs instead of blaming the field
            // (Tinycast/Features/TextInjection/Service/TextInjector.swift:123-129).
            if accessibility_granted() {
                self.error("Click into a text field first.", cx);
            } else {
                request_accessibility();
                self.error(ACCESSIBILITY, cx);
            }
            return;
        }
        let snapshot = self.snapshot.borrow().clone();
        let history = crate::clipboard::recent_text_for_expansion();
        let mut run = SnippetRun {
            generation: self.next_generation(),
            id,
            snapshot,
            capture: Captured::new(target, &history),
            arguments: Arguments::new(),
            matched,
            copy,
            prompted: false,
        };
        let reads_selection = run
            .snapshot
            .prepare(
                &run.id,
                run.capture.context.clone(),
                run.capture.clock.clone(),
            )
            .is_ok_and(|prepared| prepared.reads_selection());
        if reads_selection {
            run.capture.read_selection();
        }
        if reads_selection
            && run.capture.context.selection.is_empty()
            && run.matched.is_none()
            && !run.copy
            && let Some(target) = run.capture.target.clone()
        {
            let runtime = self.clone();
            cx.spawn(async move |cx| {
                let executor = cx.background_executor().clone();
                run.capture.context.selection = target
                    .selection_with_copy(async |delay| {
                        executor.timer(delay).await;
                        runtime.generation.get() == run.generation
                    })
                    .await
                    .ok()
                    .flatten()
                    .unwrap_or_default();
                cx.update(|cx| runtime.advance_snippet(run, cx));
            })
            .detach();
        } else {
            self.advance_snippet(run, cx);
        }
    }

    fn advance_snippet(self: &Rc<Self>, mut run: SnippetRun, cx: &mut App) {
        let current = |run: &SnippetRun| {
            self.generation.get() == run.generation
                && run
                    .matched
                    .as_ref()
                    .is_none_or(|matched| self.keywords.borrow().is_current(matched))
        };
        if !current(&run) {
            return;
        }
        let prepared = match run.snapshot.prepare(
            &run.id,
            run.capture.context.clone(),
            run.capture.clock.clone(),
        ) {
            Ok(prepared) => prepared,
            Err(error) => {
                if run.matched.is_none() {
                    self.error(error, cx);
                }
                return;
            }
        };
        let expansion = match prepared.run(&run.arguments) {
            Ok(expansion) => expansion,
            Err(_) if run.prompted => {
                self.error("Fill the required arguments.", cx);
                self.pending.replace(Some(Pending::Snippet(run)));
                return;
            }
            Err(fields) => {
                if let Some(matched) = run.matched.as_ref()
                    && !self.keywords.borrow_mut().begin_prompt(matched)
                {
                    return;
                }
                let title = prepared.name.to_owned();
                let values = run.arguments.clone();
                let verb = if run.copy {
                    "Copy Snippet"
                } else {
                    "Paste Snippet"
                };
                run.prompted = true;
                self.pending.replace(Some(Pending::Snippet(run)));
                self.present(Screen::Arguments(title, fields, values, verb), cx);
                return;
            }
        };
        let name = prepared.name.to_owned();
        let confirm = prepared.confirm;
        if run.copy {
            match MacLinks.copy_link(&expansion.text) {
                Ok(()) => {
                    self.hide(cx);
                    if confirm {
                        self.feedback(format!("Copied {name}"), cx);
                    }
                }
                Err(error) => self.error(error, cx),
            }
            return;
        }
        let Some(target) = run.capture.target.clone() else {
            return;
        };
        if run.matched.is_none() || run.prompted {
            self.hide(cx);
        }
        let runtime = self.clone();
        cx.spawn(async move |cx| {
            let executor = cx.background_executor().clone();
            let current = || {
                runtime.generation.get() == run.generation
                    && run
                        .matched
                        .as_ref()
                        .is_none_or(|matched| runtime.keywords.borrow().is_current(matched))
            };
            if run.prompted && run.matched.is_some() {
                if target.activate().is_err() {
                    runtime.keywords.borrow_mut().finish_prompt();
                    return;
                }
                executor.timer(Duration::from_millis(75)).await;
            }
            let insertion = run.matched.as_ref().map_or(Insertion::Explicit, |matched| {
                Insertion::Keyword(&matched.typed)
            });
            let result = target
                .deliver(&expansion, insertion, current, async |delay| {
                    executor.timer(delay).await;
                    current()
                })
                .await;
            let still_current = current();
            if run.prompted && run.matched.is_some() && still_current {
                runtime.keywords.borrow_mut().finish_prompt();
            }
            if still_current {
                cx.update(|cx| match result {
                    Ok(()) if confirm => runtime.feedback(format!("Inserted {name}"), cx),
                    Err(error) if run.matched.is_none() => runtime.error(error, cx),
                    _ => {}
                });
            }
        })
        .detach();
    }

    pub(super) fn resume(self: &Rc<Self>, arguments: Arguments, cx: &mut App) {
        let pending = self.pending.take();
        match pending {
            Some(Pending::Link(mut run)) => {
                run.arguments.extend(arguments);
                self.advance_link(run, cx);
            }
            Some(Pending::Snippet(mut run)) => {
                run.arguments.extend(arguments);
                self.advance_snippet(run, cx);
            }
            None => {}
        }
    }

    pub(super) fn feedback(self: &Rc<Self>, message: String, cx: &mut App) {
        use islandcast_ui::theme;

        let Some(pill) = crate::Island::resting_frame() else {
            return;
        };
        let width = 300.0;
        let height = f64::from(theme::size::HEADER_HEIGHT);
        let frame = islandcast_core::Rect {
            x: pill.x + (pill.width - width) / 2.0,
            y: pill.y - height - f64::from(theme::spacing::MD),
            width,
            height,
        };
        let options = crate::panel_options(width, height);
        let Ok(window) = cx.open_window(options, |_, cx| cx.new(|_| Feedback(message))) else {
            return;
        };
        let panel = window
            .update(cx, |_, window, _| islandcast_mac::Panel::adopt_pill(window))
            .ok()
            .flatten();
        cx.spawn(async move |cx| {
            if let Some(panel) = &panel {
                panel.place(Some(frame));
            }
            cx.background_executor().timer(Duration::from_secs(2)).await;
            if let Some(panel) = panel {
                panel.place(None);
            }
            window
                .update(cx, |_, window, _| window.remove_window())
                .ok();
        })
        .detach();
    }
}

struct Feedback(String);

impl Render for Feedback {
    fn render(
        &mut self,
        _: &mut gpui_kit::Window,
        _: &mut gpui_kit::Context<Self>,
    ) -> impl IntoElement {
        use islandcast_ui::theme;
        div()
            .size_full()
            .flex()
            .justify_center()
            .items_center()
            .rounded(px(theme::radius::PANEL))
            .bg(theme::panel_scrim())
            .text_color(theme::text_primary())
            .text_size(px(theme::font::ROW_TITLE))
            .child(self.0.clone())
    }
}
