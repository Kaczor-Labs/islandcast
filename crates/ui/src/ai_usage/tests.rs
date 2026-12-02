use std::cell::RefCell;
use std::rc::Rc;

use gpui_kit::test::TestWindowExt;
use gpui_kit::{TestAppContext, WindowOptions};
use islandcast_core::ai_usage::Provider;

use super::settings::{AccountsSettings, Change};
use super::*;

#[gpui_kit::test]
fn refresh_asks_once_and_a_result_ends_the_check(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let account = Account::new(Provider::Codex, "Work", "", "");
    let id = account.id;
    let (window, page) = cx
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |_, cx| {
                cx.new(|_| Page::new(vec![account], Cache::default(), || 1_000.0))
            })
        })
        .expect("the window opens");
    let requests = Rc::new(RefCell::new(Vec::new()));
    cx.update(|cx| {
        let requests = requests.clone();
        cx.subscribe(&page, move |_, request: &Request, _| {
            requests.borrow_mut().push(*request)
        })
        .detach();
    });
    cx.update_window(window, |_, window, cx| window.click("ai-usage-refresh", cx))
        .expect("the window is open");
    assert_eq!(*requests.borrow(), [Request::Refresh]);

    cx.update(|cx| {
        page.update(cx, |page, cx| {
            assert_eq!(page.start_checking(vec![id, id], cx), [id]);
            page.record(id, Err(Error::Timeout("slow".into())), 1_000, cx);
            assert_eq!(page.start_checking(vec![id], cx), [id]);
            assert_eq!(
                page.cache().entries[&id].error.as_deref(),
                Some("slow"),
                "a failure is kept for the card"
            );
        })
    });
}

#[gpui_kit::test]
fn adding_an_account_reports_its_fields(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (window, page) = cx
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                cx.new(|cx| AccountsSettings::new(Vec::new(), window, cx))
            })
        })
        .expect("the window opens");
    let changes = Rc::new(RefCell::new(Vec::new()));
    cx.update(|cx| {
        let changes = changes.clone();
        cx.subscribe(&page, move |_, change: &Change, _| {
            changes.borrow_mut().push(change.clone())
        })
        .detach();
    });
    cx.update_window(window, |_, window, cx| window.click("ai-usage-add", cx))
        .expect("the window is open");
    let added = changes.borrow().clone();
    let [Change::Add(account)] = added.as_slice() else {
        panic!("one account is added: {added:?}");
    };
    assert_eq!(account.provider, Provider::Claude);
    assert_eq!(account.label, "Claude Code");
    assert_eq!(
        (account.binary.as_ref(), account.profile.as_ref()),
        (None, None)
    );
}
