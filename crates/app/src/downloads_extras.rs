//! Startup and launcher effects for the calculator and download extras.

use gpui_kit::{App, AppContext, ClipboardItem, Global};
use islandcast_core::downloads_extras::{
    Cancellation, Store,
    commands::Settings,
    inline::{Action, Calculation, NumberFormat, RateSchedule, Rates},
};
use islandcast_mac::downloads_extras::calculator;

struct Database(Store);
impl Global for Database {}

pub(super) fn setup(island: &std::rc::Rc<super::Island>, cx: &mut App) {
    let store = super::data_folder().and_then(|folder| match Store::open(&folder) {
        Ok(store) => Some(store),
        Err(error) => {
            eprintln!("Islandcast could not open downloads storage: {error}");
            None
        }
    });
    let rates = store
        .as_ref()
        .and_then(|store| Rates::load(store).ok().flatten());
    let mut schedule = RateSchedule::from_cache(rates.as_ref());
    let english = store
        .as_ref()
        .and_then(|store| Settings::load(store).ok())
        .is_some_and(|settings| settings.english_numbers);
    let view = island.view.clone();
    view.update(cx, |view, cx| {
        let numbers = english.then_some(NumberFormat::ENGLISH);
        view.palette_mut()
            .set_calculator(calculator::environment(numbers), rates);
        cx.notify();
    });
    if let Some(store) = store {
        cx.set_global(Database(store));
    }
    cx.spawn(async move |cx| {
        loop {
            let delay = schedule.delay(islandcast::now() as i64);
            cx.background_executor().timer(delay).await;
            let response = cx
                .background_executor()
                .spawn(async { calculator::refresh(&Cancellation::default()) })
                .await;
            if let Ok((rates, complete)) = response {
                if complete {
                    schedule.completed(&rates);
                }
                let _ = cx.update(|cx| {
                    let english = cx
                        .try_global::<Database>()
                        .and_then(|db| Settings::load(&db.0).ok())
                        .is_some_and(|settings| settings.english_numbers);
                    if complete
                        && let Some(db) = cx.try_global::<Database>()
                        && let Err(error) = rates.save(&db.0)
                    {
                        eprintln!("Islandcast could not save exchange rates: {error}");
                    }
                    view.update(cx, |view, cx| {
                        let numbers = english.then_some(NumberFormat::ENGLISH);
                        view.palette_mut()
                            .set_calculator(calculator::environment(numbers), Some(rates));
                        cx.notify();
                    });
                });
                if complete {
                    continue;
                }
            }
            schedule.retry_after_attempt(islandcast::now() as i64);
        }
    })
    .detach();
}

pub(super) fn accept(
    calculation: &Calculation,
    action: Action,
    format: NumberFormat,
    cx: &mut App,
) {
    if cx.has_global::<Database>() {
        let db = cx.global_mut::<Database>();
        if let Err(error) = calculation.accept_with_format(&mut db.0, action, format) {
            eprintln!("Islandcast could not save calculator history: {error}");
        }
    }
    if action != Action::Chain
        && let Some(text) = calculation.action_text(action, format)
    {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
    }
}
