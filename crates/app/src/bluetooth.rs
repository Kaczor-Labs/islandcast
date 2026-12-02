//! Bluetooth accessories: the low-battery notice in the pill and the noise control commands.
//! Levels are read when an accessory connects or disconnects, when the launcher opens and when a
//! dismissed notice may come back; nothing polls.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Instant;

use gpui_kit::{App, AppContext, AsyncApp, Task};
use islandcast_core::bluetooth::{Accessory, LowBattery, NoiseControl, Settings, Switch, Watch};
use islandcast_core::launcher::command::{self, Command};
use islandcast_core::launcher::system_action::Feedback;
use islandcast_mac::bluetooth as mac;
use islandcast_ui::settings::island::BluetoothNotice;

use super::{Island, images, read, write};

const PREFS: &str = "bluetooth-settings.json";

const COMMANDS: [(Command, NoiseControl); 4] = [
    (
        Command::NoiseControlAnc,
        NoiseControl::ActiveNoiseCancellation,
    ),
    (
        Command::NoiseControlTransparency,
        NoiseControl::Transparency,
    ),
    (Command::NoiseControlAdaptive, NoiseControl::Adaptive),
    (Command::NoiseControlOff, NoiseControl::Off),
];

struct Runtime {
    island: Rc<Island>,
    settings: Settings,
    watch: Watch,
    accessories: Vec<Accessory>,
    shown: Option<LowBattery>,
    started: Instant,
    wake: Option<Task<()>>,
    /// A read is under way; `Some(true)` when another was asked for meanwhile.
    reading: Option<bool>,
}

thread_local! {
    static RUNTIME: RefCell<Option<Runtime>> = const { RefCell::new(None) };
}

/// The saved notice settings, for the Settings page that opens before [`setup`] runs.
pub(super) fn settings() -> Settings {
    Settings::decode(&read(PREFS).unwrap_or_default())
}

pub(super) fn setup(island: &Rc<Island>, cx: &mut App) {
    RUNTIME.set(Some(Runtime {
        island: island.clone(),
        settings: settings(),
        watch: Watch::default(),
        accessories: Vec::new(),
        shown: None,
        started: Instant::now(),
        wake: None,
        reading: None,
    }));
    island.view.update(cx, |launcher, cx| {
        let owned = |id: &str| COMMANDS.iter().any(|(command, _)| command.id() == id);
        let entries = command::entries()
            .into_iter()
            .filter(|entry| owned(&entry.id));
        launcher
            .palette_mut()
            .index
            .replace_commands(owned, entries);
        cx.notify();
    });
    cx.subscribe(
        &island.settings.island,
        |page, change: &BluetoothNotice, cx| {
            let settings = change.0.clone();
            write(PREFS, &settings.encode());
            let island = RUNTIME.with_borrow_mut(|runtime| {
                let runtime = runtime.as_mut()?;
                runtime.settings = settings.clone();
                Some(runtime.island.clone())
            });
            if let Some(island) = island {
                let _ = island.settings.window.update(cx, |_, window, cx| {
                    page.update(cx, |page, cx| page.set_bluetooth(settings, window, cx));
                });
            }
            apply(cx);
        },
    )
    .detach();
    let executor = cx.foreground_executor().clone();
    let app = cx.to_async();
    mac::on_accessories_changed(move || {
        let app = app.clone();
        executor.spawn(async move { app.update(refresh) }).detach();
    });
    refresh(cx);
}

/// Reads every accessory's levels again, then updates the notice.
pub(super) fn refresh(cx: &mut App) {
    let start = RUNTIME.with_borrow_mut(|runtime| {
        let runtime = runtime.as_mut()?;
        match &mut runtime.reading {
            Some(again) => {
                *again = true;
                None
            }
            None => {
                runtime.reading = Some(false);
                Some(())
            }
        }
    });
    if start.is_none() {
        return;
    }
    cx.spawn(async move |cx: &mut AsyncApp| {
        let hid = if cx.update(|_| mac::any_connected()) {
            cx.background_spawn(async { mac::hid_levels() }).await
        } else {
            Vec::new()
        };
        cx.update(|cx| {
            let accessories = mac::accessories(&hid);
            let again = RUNTIME.with_borrow_mut(|runtime| {
                let runtime = runtime.as_mut()?;
                runtime.accessories = accessories;
                runtime.reading.take()
            });
            apply(cx);
            if again == Some(true) {
                refresh(cx);
            }
        });
    })
    .detach();
}

/// Shows the notice the last read calls for and sets one timer for a dismissed notice's return.
fn apply(cx: &mut App) {
    let Some((island, notice, wake)) = RUNTIME.with_borrow_mut(|runtime| {
        let runtime = runtime.as_mut()?;
        let now = runtime.started.elapsed();
        let notice = runtime
            .watch
            .update(&runtime.accessories, &runtime.settings, now);
        runtime.shown = notice.clone();
        let wake = runtime
            .watch
            .next_wake()
            .map(|wake| wake.saturating_sub(now));
        Some((runtime.island.clone(), notice, wake))
    }) else {
        return;
    };
    let timer = wake.map(|wake| {
        cx.spawn(async move |cx: &mut AsyncApp| {
            cx.background_executor().timer(wake).await;
            cx.update(refresh);
        })
    });
    RUNTIME.with_borrow_mut(|runtime| {
        if let Some(runtime) = runtime {
            runtime.wake = timer;
        }
    });
    let width = notice.as_ref().map_or(
        islandcast_core::island::PILL_WIDTH,
        islandcast_ui::bluetooth::pill_width,
    );
    island.pill_view.update(cx, |pill, cx| {
        pill.set_bluetooth_notice(notice, dismiss, images(), cx)
    });
    if island.bluetooth_pill_width.replace(width) != width {
        cx.spawn(async move |cx: &mut AsyncApp| island.place_now(cx))
            .detach();
    }
}

fn dismiss(cx: &mut App) {
    RUNTIME.with_borrow_mut(|runtime| {
        if let Some(runtime) = runtime
            && let Some(shown) = &runtime.shown
        {
            runtime.watch.dismiss(&shown.id, runtime.started.elapsed());
        }
    });
    apply(cx);
}

/// Runs one of the noise control commands.
pub(super) fn run(island: &Rc<Island>, command: Command, cx: &mut App) {
    let Some(&(_, mode)) = COMMANDS.iter().find(|(owned, _)| *owned == command) else {
        return;
    };
    let feedback = match mac::set_noise_control(mode) {
        Ok(switch) => Feedback {
            title: format!("Noise Control: {}", mode.title()),
            is_no_op: switch == Switch::Already,
        },
        Err(refusal) => Feedback {
            title: refusal.message(),
            is_no_op: true,
        },
    };
    let island = island.clone();
    cx.spawn(async move |cx: &mut AsyncApp| {
        island.hide(cx);
        island.display_sound.show_message(feedback, cx);
    })
    .detach();
}
