//! Connects the island's Agents page and its Settings page to the saved accounts and the CLIs.
//!
//! Nothing here runs on a timer: accounts are read when the page opens (those not checked in the
//! last minute) and when Refresh is pressed, each on a thread of its own that ends with its CLI.

use std::cell::OnceCell;
use std::path::PathBuf;
use std::rc::Rc;

use gpui_kit::{AnyView, App, AppContext, Entity, Global, Window};
use islandcast::now;
use islandcast_core::ai_usage::{self, Account, Store, Uuid};
use islandcast_core::settings::tab::Tab;
use islandcast_ui::ai_usage::settings::{AccountsSettings, Change};
use islandcast_ui::ai_usage::{Page, Request};

use crate::{Island, data_folder};

struct Feature {
    store: Option<Store>,
    page: Entity<Page>,
    settings: Option<Entity<AccountsSettings>>,
    /// Why the saved accounts could not be read at launch.
    note: Option<String>,
}

impl Global for Feature {}

fn seconds() -> i64 {
    now() as i64
}

/// Loads the saved accounts and their last known reports, so the page can draw them at once.
pub(super) fn setup(island: &Rc<OnceCell<Rc<Island>>>, cx: &mut App) {
    let store = data_folder().map(Store::new);
    let (accounts, note) = match store.as_ref().map(Store::load_accounts) {
        Some(Ok(accounts)) => (accounts, None),
        Some(Err(error)) => {
            eprintln!("Islandcast could not load the AI accounts: {error}");
            (
                Vec::new(),
                Some(format!("Couldn’t read the saved accounts: {error}")),
            )
        }
        None => (Vec::new(), None),
    };
    let cache = store.as_ref().map(Store::load_cache).unwrap_or_default();
    let page = cx.new(|_| Page::new(accounts, cache, now));
    let island = island.clone();
    cx.subscribe(&page, move |page, request: &Request, cx| match request {
        Request::Refresh => {
            let ids = page
                .read(cx)
                .accounts()
                .iter()
                .map(|account| account.id)
                .collect();
            refresh(ids, cx);
        }
        Request::OpenSettings => {
            if let Some(island) = island.get() {
                let island = island.clone();
                cx.spawn(async move |cx| island.show_settings(Some(Tab::AiUsage), cx))
                    .detach();
            }
        }
    })
    .detach();
    cx.set_global(Feature {
        store,
        page,
        settings: None,
        note,
    });
}

/// The AI Usage page in Settings.
pub(super) fn panes(window: &mut Window, cx: &mut App) -> Vec<(Tab, AnyView)> {
    let Some(feature) = cx.try_global::<Feature>() else {
        return Vec::new();
    };
    let (accounts, note) = (
        feature.page.read(cx).accounts().to_vec(),
        feature.note.clone(),
    );
    let settings = cx.new(|cx| {
        let mut settings = AccountsSettings::new(accounts, window, cx);
        settings.set_note(note, cx);
        settings
    });
    cx.subscribe(&settings, |_, change: &Change, cx| {
        apply(change.clone(), cx)
    })
    .detach();
    cx.global_mut::<Feature>().settings = Some(settings.clone());
    vec![(Tab::AiUsage, settings.into())]
}

/// Shows the Agents page in the open island with the cached values, then re-reads the accounts
/// that are due.
pub(super) fn show(island: &Rc<Island>, cx: &mut App) {
    let Some(feature) = cx.try_global::<Feature>() else {
        return;
    };
    let page = feature.page.clone();
    island.view.update(cx, |view, cx| {
        view.show_page_closed_by_escape(page.clone().into(), cx)
    });
    let due = {
        let page = page.read(cx);
        page.cache().due(page.accounts(), seconds())
    };
    refresh(due, cx);
}

fn apply(change: Change, cx: &mut App) {
    let feature = cx.global::<Feature>();
    let (page, settings, store) = (
        feature.page.clone(),
        feature.settings.clone(),
        feature.store.clone(),
    );
    let mut accounts = page.read(cx).accounts().to_vec();
    match change {
        Change::Add(account) => accounts.push(account),
        Change::Remove(id) => accounts.retain(|account| account.id != id),
        Change::Pin(id, pinned) => {
            if let Some(account) = accounts.iter_mut().find(|account| account.id == id) {
                account.pinned = pinned;
            }
        }
    }
    let note = match &store {
        Some(store) => store
            .save_accounts(&accounts)
            .err()
            .map(|error| format!("Couldn’t save the accounts: {error}")),
        None => Some("Couldn’t find Islandcast’s data folder, so accounts aren’t saved.".into()),
    };
    page.update(cx, |page, cx| page.set_accounts(accounts.clone(), cx));
    save_cache(store.as_ref(), &page, cx);
    if let Some(settings) = settings {
        settings.update(cx, |settings, cx| {
            settings.set_accounts(accounts, cx);
            settings.set_note(note, cx);
        });
    }
}

fn save_cache(store: Option<&Store>, page: &Entity<Page>, cx: &App) {
    if let Some(Err(error)) = store.map(|store| store.save_cache(page.read(cx).cache())) {
        eprintln!("Islandcast could not save the AI usage cache: {error}");
    }
}

/// Reads the given accounts, each on its own thread, and records each result as it arrives.
fn refresh(ids: Vec<Uuid>, cx: &mut App) {
    let Some(feature) = cx.try_global::<Feature>() else {
        return;
    };
    let (page, store) = (feature.page.clone(), feature.store.clone());
    let started = page.update(cx, |page, cx| page.start_checking(ids, cx));
    let accounts: Vec<Account> = page
        .read(cx)
        .accounts()
        .iter()
        .filter(|account| started.contains(&account.id))
        .cloned()
        .collect();
    if accounts.is_empty() {
        return;
    }
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let dirs = ai_usage::search_dirs(std::env::var_os("PATH"), home.as_deref());
    for account in accounts {
        let (sender, result) = async_channel::bounded(1);
        let (dirs, home) = (dirs.clone(), home.clone());
        let id = account.id;
        let spawned = std::thread::Builder::new()
            .name("ai-usage".into())
            .spawn(move || {
                let fetched = ai_usage::fetch(
                    &account,
                    &dirs,
                    home.as_deref(),
                    ai_usage::TIMEOUT,
                    seconds(),
                );
                let _ = sender.send_blocking(fetched);
            });
        let (page, store) = (page.clone(), store.clone());
        if let Err(error) = spawned {
            let failed = Err(ai_usage::Error::Other(format!(
                "could not start a thread: {error}"
            )));
            page.update(cx, |page, cx| page.record(id, failed, seconds(), cx));
            continue;
        }
        cx.spawn(async move |cx| {
            // A worker that died without answering must not leave the account checking forever.
            let fetched = result.recv().await.unwrap_or_else(|_| {
                Err(ai_usage::Error::Other(
                    "check thread stopped unexpectedly".into(),
                ))
            });
            cx.update(|cx| {
                page.update(cx, |page, cx| page.record(id, fetched, seconds(), cx));
                save_cache(store.as_ref(), &page, cx);
            });
        })
        .detach();
    }
}
