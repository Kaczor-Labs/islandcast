//! Renders the island, the launcher and Settings offscreen at two pixels per point, over a backdrop
//! that stands in for a wallpaper, and writes each state as a PNG. The system blur cannot be drawn
//! offscreen, so a flat tint stands in for it.
//!
//! `cargo run -p islandcast --example shots -- <folder>`

#[path = "shots/text_items.rs"]
mod text_items;

use std::cell::{Cell, OnceCell};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::test::TestWindowExt;
use gpui_kit::{
    AnyView, AnyWindowHandle, App, AppContext, Bounds, Context, Entity, HeadlessAppContext, Window,
    WindowBounds, WindowOptions, assets::Assets, div, linear_color_stop, linear_gradient, point,
    prelude::*, px, rgb, rgba, size,
};
use islandcast::{images, now};
use islandcast_core::chord::{Chord, Modifiers};
use islandcast_core::hyper_key::{
    ConflictingApp, Diagnostics, KeyboardTap, PhysicalKey, Preferences, QuickPress, SecureInput,
    Severity, Status, Takeover,
};
use islandcast_core::island::{PILL_HEIGHT, PILL_WIDTH};
use islandcast_core::launcher::command;
use islandcast_core::launcher::index::{Entry, Index, Kind};
use islandcast_core::launcher::palette::Palette;
use islandcast_core::launcher::search_text::SearchSensitivity;
use islandcast_core::launcher::system_action::SystemAction;
use islandcast_core::launcher::{DEFAULT_SHORTCUT, PANEL_HEIGHT, PANEL_WIDTH};
use islandcast_core::settings::tab::Tab;
use islandcast_ui::island::{Morph, Outline, Pill};
use islandcast_ui::launcher::Launcher;
use islandcast_ui::launcher::settings::Items;
use islandcast_ui::settings::about::About;
use islandcast_ui::settings::backup::Backup;
use islandcast_ui::settings::general::{General, Values};
use islandcast_ui::settings::hyper_key::Snapshot;
use islandcast_ui::settings::{Settings, WINDOW};

mod capture_shots;
#[path = "clipboard/shots.rs"]
mod clipboard;
#[path = "shots/downloads_extras.rs"]
mod downloads_extras;
#[path = "shots/island_pages.rs"]
mod island_pages;
#[path = "shots/keyboard_mouse.rs"]
mod keyboard_mouse;

const STAGE: (f32, f32) = (1000.0, 640.0);
const SETTINGS_STAGE: (f32, f32) = (1100.0, 840.0);
/// How far the Applications page is scrolled to show its list under the search scopes.
const APPLICATIONS_LIST_TOP: f32 = 470.0;
const TOP: f32 = 70.0;
const PANEL: (f32, f32) = (PANEL_WIDTH as f32, PANEL_HEIGHT as f32);
const PILL: (f32, f32) = (PILL_WIDTH as f32, PILL_HEIGHT as f32);

/// The backdrop, the stand-in for the blur, and the surface under test.
struct Stage {
    size: (f32, f32),
    outline: Rc<Cell<Outline>>,
    surface: AnyView,
    surface_size: (f32, f32),
    /// Where the system would draw a titled window's three buttons, if the surface is one.
    window_buttons: Option<(f32, f32)>,
}

impl Stage {
    /// The Settings window: a titled window, whose whole frame is its backdrop and whose three
    /// buttons the system would draw.
    fn settings(view: AnyView) -> Self {
        Self {
            size: SETTINGS_STAGE,
            outline: Rc::new(Cell::new(Outline {
                x: 0.0,
                y: 0.0,
                width: WINDOW.0,
                height: WINDOW.1,
                radius: 0.0,
            })),
            surface: view,
            surface_size: WINDOW,
            window_buttons: Some(islandcast_ui::settings::TRAFFIC_LIGHTS),
        }
    }
}

impl Render for Stage {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let outline = self.outline.get();
        let left = (self.size.0 - self.surface_size.0) / 2.0;
        let bands = (0..5).map(|band| {
            let (from, to) = if band % 2 == 0 {
                (0x0005_0505, 0x00C8_C8C8)
            } else {
                (0x00C8_C8C8, 0x0005_0505)
            };
            div().flex_1().h_full().bg(linear_gradient(
                115.0,
                linear_color_stop(rgb(from), 0.0),
                linear_color_stop(rgb(to), 1.0),
            ))
        });
        div()
            .size_full()
            .relative()
            .child(div().absolute().inset_0().flex().children(bands))
            .child(
                div()
                    .absolute()
                    .left(px(left + outline.x))
                    .top(px(TOP + outline.y))
                    .w(px(outline.width))
                    .h(px(outline.height))
                    .rounded(px(outline.radius))
                    .bg(rgba(0x3636_38D9)),
            )
            .child(
                div()
                    .absolute()
                    .left(px(left))
                    .top(px(TOP))
                    .w(px(self.surface_size.0))
                    .h(px(self.surface_size.1))
                    .child(self.surface.clone()),
            )
            .children(self.window_buttons.map(|(x, y)| {
                // Stand-ins for the buttons macOS draws: 14 points across, 23 apart.
                let button = |color: u32| {
                    div()
                        .flex_none()
                        .size(px(14.0))
                        .rounded_full()
                        .bg(rgb(color))
                };
                div()
                    .absolute()
                    .left(px(left + x))
                    .top(px(TOP + y))
                    .flex()
                    .gap(px(9.0))
                    .child(button(0x00FF_5F57))
                    .child(button(0x00FE_BC2E))
                    .child(button(0x0028_C840))
            }))
    }
}

fn context() -> HeadlessAppContext {
    let mut cx = HeadlessAppContext::with_platform(
        gpui_kit::platform::current_platform(true).text_system(),
        Arc::new(Assets),
        gpui_kit::platform::current_headless_renderer,
    );
    cx.update(|cx| {
        gpui_kit::init(cx);
        Theme::change(ThemeMode::Dark, None, cx);
    });
    cx
}

fn options(stage: (f32, f32)) -> WindowOptions {
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds {
            origin: Default::default(),
            size: size(px(stage.0), px(stage.1)),
        })),
        focus: false,
        show: false,
        ..Default::default()
    }
}

fn capture(cx: &mut HeadlessAppContext, window: AnyWindowHandle, folder: &Path, name: &str) {
    // Twice: the stage learns the outline from the first pass.
    for _ in 0..2 {
        cx.update_window(window, |_, window, cx| window.render_frame(cx))
            .expect("the window is open");
        cx.run_until_parked();
    }
    cx.update_window(window, |_, window, cx| window.render_frame(cx))
        .expect("the window is open");
    let image = cx
        .capture_screenshot(window)
        .expect("offscreen rendering is available");
    image
        .save(folder.join(name))
        .expect("the folder is writable");
    println!("{name}");
}

/// A launcher over system applications only, with a few favorites and some history.
fn palette() -> (Palette, HashSet<String>) {
    let applications = [
        ("Calendar", "com.apple.iCal"),
        ("Maps", "com.apple.Maps"),
        ("Mail", "com.apple.mail"),
        ("Messages", "com.apple.MobileSMS"),
        ("Music", "com.apple.Music"),
        ("Notes", "com.apple.Notes"),
        ("Safari", "com.apple.Safari"),
        ("Terminal", "com.apple.Terminal"),
    ]
    .into_iter()
    .map(|(name, bundle)| {
        let path = match name {
            "Terminal" => "/System/Applications/Utilities/Terminal.app".to_owned(),
            "Safari" => "/System/Cryptexes/App/System/Applications/Safari.app".to_owned(),
            _ => format!("/System/Applications/{name}.app"),
        };
        let mut entry = Entry::new(path, name, Kind::Application);
        entry.bundle_id = Some(bundle.to_owned());
        entry.build_search_profile();
        entry
    })
    .collect();
    let mut palette = Palette::new(Index::new(applications, command::entries()));
    capture_shots::register(&mut palette);
    // A hot key on a favourite, one on a plain row, and one a feature reported for its command.
    let option = |key_code| Chord {
        key_code,
        modifiers: Modifiers {
            option: true,
            ..Modifiers::default()
        },
    };
    palette.app_hotkeys.set("com.apple.mail", Some(option(46)));
    palette
        .app_hotkeys
        .set("com.apple.Terminal", Some(DEFAULT_SHORTCUT));
    palette.replace_hotkey_caps(
        |_| false,
        [(
            SystemAction::VolumeUp.entry_id(),
            DEFAULT_SHORTCUT.keycaps(),
        )],
    );
    for key in [
        "com.apple.Safari",
        "com.apple.Notes",
        "com.apple.mail",
        "com.apple.iCal",
    ] {
        palette.favorites.toggle(key);
    }
    for (key, visits) in [
        ("com.apple.Maps", 4),
        ("com.apple.Music", 3),
        ("com.apple.Terminal", 2),
    ] {
        for _ in 0..visits {
            palette.ranking.visit(key, None, now());
        }
    }
    let running = palette
        .index
        .entries()
        .iter()
        .filter(|entry| matches!(entry.name.as_str(), "Safari" | "Mail" | "Finder"))
        .map(|entry| entry.id.clone())
        .collect();
    (palette, running)
}

fn pill(cx: &mut HeadlessAppContext, folder: &Path) {
    let outline = Outline {
        x: 0.0,
        y: 0.0,
        width: PILL.0,
        height: PILL.1,
        radius: PILL.1 / 2.0,
    };
    let (window, _) = cx
        .update(|cx| {
            gpui_kit::open_window(options(STAGE), cx, |_, cx| {
                let pill = cx.new(|_| Pill::new(|_| {}, |_| {}));
                cx.new(|_| Stage {
                    size: STAGE,
                    outline: Rc::new(Cell::new(outline)),
                    surface: pill.into(),
                    surface_size: PILL,
                    window_buttons: None,
                })
            })
        })
        .expect("the stage opens");
    cx.simulate_window_scale_factor_change(window, 2.0);
    capture(cx, window, folder, "01-pill.png");
}

struct Scene {
    window: AnyWindowHandle,
    morph: Entity<Morph>,
    view: Entity<Launcher>,
}

fn launcher(cx: &mut HeadlessAppContext, (palette, running): (Palette, HashSet<String>)) -> Scene {
    let slot = Rc::new(Cell::new(None));
    let mut palette = palette;
    downloads_extras::calculator(&mut palette);
    let (window, _) = cx
        .update(|cx| {
            let slot = slot.clone();
            gpui_kit::open_window(options(STAGE), cx, move |window, cx| {
                let outline = Rc::new(Cell::new(Outline {
                    x: (PANEL.0 - PILL.0) / 2.0,
                    y: 0.0,
                    width: PILL.0,
                    height: PILL.1,
                    radius: PILL.1 / 2.0,
                }));
                let view = cx.new(|cx| {
                    let mut view = Launcher::new(palette, images(), "0.1.0", now, window, cx);
                    view.set_running(running, cx);
                    view
                });
                let report = outline.clone();
                let morph = cx.new(|_| {
                    Morph::new(
                        view.clone().into(),
                        PILL,
                        PANEL,
                        move |outline, _: &mut App| report.set(outline),
                        |_| {},
                    )
                });
                slot.set(Some((morph.clone(), view)));
                cx.new(|_| Stage {
                    size: STAGE,
                    outline,
                    surface: morph.into(),
                    surface_size: PANEL,
                    window_buttons: None,
                })
            })
        })
        .expect("the stage opens");
    cx.simulate_window_scale_factor_change(window, 2.0);
    let (morph, view) = slot.take().expect("the views were built");
    Scene {
        window,
        morph,
        view,
    }
}

/// Settings over the launcher's settings, every page in turn.
fn settings(cx: &mut HeadlessAppContext, folder: &Path, launcher: &Entity<Launcher>) {
    let slot = Rc::new(Cell::new(None));
    let backup = Rc::new(OnceCell::new());
    let application_page = Rc::new(OnceCell::new());
    let (window, _) = cx
        .update(|cx| {
            let (slot, launcher, backup) = (slot.clone(), launcher.clone(), backup.clone());
            let application_page = application_page.clone();
            gpui_kit::open_window(options(SETTINGS_STAGE), cx, move |window, cx| {
                let values = Values {
                    shortcut: Some(DEFAULT_SHORTCUT),
                    shortcut_note: None,
                    sensitivities: SearchSensitivity::ALL
                        .iter()
                        .map(|sensitivity| sensitivity.title().into())
                        .collect(),
                    sensitivity: 1,
                    ranking_is_empty: false,
                    shows_suggestions: false,
                    preferences: Default::default(),
                    launch_at_login: false,
                    login_note: None,
                    system_number_format: Default::default(),
                };
                let general = cx.new(|cx| {
                    let mut general = General::new(values, images(), window, cx);
                    general.set_hyper_key(hyper_snapshot(false), window, cx);
                    general
                });
                downloads_extras::general(&general, cx);
                let backup_view = cx.new(|_| Backup::new(None, images()));
                let _ = backup.set(backup_view.clone());
                let about = cx.new(|_| About::new("0.1.0", images()));
                let applications = cx.new(|cx| {
                    Items::new(launcher.clone(), Kind::Application, images(), window, cx)
                });
                let _ = application_page.set(applications.clone());
                let system_actions = cx.new(|cx| {
                    Items::new(launcher.clone(), Kind::SystemAction, images(), window, cx)
                });
                let capture = cx.new(|cx| {
                    islandcast_ui::settings::capture::CapturePage::new(
                        capture_shots::values(),
                        images(),
                        window,
                        cx,
                    )
                });
                let island = cx.new(|cx| {
                    islandcast_ui::settings::island::Island::new(
                        true,
                        Default::default(),
                        Default::default(),
                        Default::default(),
                        window,
                        cx,
                    )
                });
                let mut panes = vec![
                    (Tab::General, general.clone().into()),
                    (Tab::Backup, backup_view.into()),
                    (Tab::Applications, applications.into()),
                    (Tab::SystemActions, system_actions.into()),
                    (Tab::About, about.into()),
                    (Tab::DisplaySound, display_sound_settings(window, cx)),
                    (
                        Tab::Emoji,
                        cx.new(|cx| {
                            islandcast_ui::settings::emoji::EmojiSettings::new(
                                launcher.clone(),
                                images(),
                                window,
                                cx,
                            )
                        })
                        .into(),
                    ),
                    (Tab::Capture, capture.into()),
                    (Tab::Island, island.into()),
                ];
                panes.extend(text_items::panes(window, cx));
                panes.extend(downloads_extras::panes(window, cx));
                panes.push((
                    Tab::Transcription,
                    cx.new(|cx| {
                        islandcast_ui::transcription_server::Page::new(
                            Default::default(),
                            window,
                            cx,
                        )
                    })
                    .into(),
                ));
                let view = cx.new(|cx| Settings::new(panes, images(), window, cx));
                slot.set(Some(general));
                cx.new(|_| Stage::settings(view.into()))
            })
        })
        .expect("the stage opens");
    cx.simulate_window_scale_factor_change(window, 2.0);
    let general: Entity<General> = slot.take().expect("the views were built");
    capture(cx, window, folder, "11-settings-general.png");
    let act = |cx: &mut HeadlessAppContext, name: &str, act: &dyn Fn(&mut Window, &mut App)| {
        cx.update_window(window, |_, window, cx| act(window, cx))
            .expect("the window is open");
        capture(cx, window, folder, name);
    };
    act(cx, "11-settings-transcription.png", &|window, cx| {
        choose_tab(window, cx, "transcription");
    });
    act(cx, "11a-settings-hyper-diagnostics.png", &|window, cx| {
        choose_tab(window, cx, "general");
        general.update(cx, |general, cx| {
            general.set_hyper_key(hyper_snapshot(true), window, cx);
            general
                .scroll_handle()
                .set_offset(point(px(0.0), px(-180.0)));
        });
    });
    act(cx, "11b-settings-hyper-conflicts.png", &|_, cx| {
        general.update(cx, |general, cx| {
            general
                .scroll_handle()
                .set_offset(point(px(0.0), px(-410.0)));
            cx.notify();
        });
    });
    act(cx, "11c-settings-hyper-tap-refused.png", &|window, cx| {
        general.update(cx, |general, cx| {
            let snapshot = Snapshot {
                status: Status::TapRefused,
                ..hyper_snapshot(false)
            };
            general.set_hyper_key(snapshot, window, cx);
            general
                .scroll_handle()
                .set_offset(point(px(0.0), px(-400.0)));
        });
    });
    cx.update_window(window, |_, window, cx| {
        general.update(cx, |general, cx| {
            general.set_hyper_key(hyper_snapshot(false), window, cx);
            general.scroll_handle().set_offset(point(px(0.0), px(0.0)));
        });
    })
    .expect("the window is open");
    act(cx, "12-settings-recording.png", &|window, cx| {
        window.click("record-show-launcher", cx);
    });
    act(cx, "13-settings-applications.png", &|window, cx| {
        window.press("escape", cx);
        choose_tab(window, cx, "applications");
    });
    let application_page = application_page.get().expect("the page was made");
    // The list starts below the search scopes.
    act(cx, "13-settings-applications-list.png", &|_, cx| {
        application_page.update(cx, |page, cx| {
            page.scroll_handle()
                .set_offset(point(px(0.0), px(-APPLICATIONS_LIST_TOP)));
            cx.notify();
        });
    });
    act(
        cx,
        "13a-settings-application-hot-key-recording.png",
        &|window, cx| {
            window.click("record-hotkey-com.apple.Maps", cx);
        },
    );
    act(
        cx,
        "13b-settings-application-hot-key-taken.png",
        &|_, cx| {
            application_page.update(cx, |page, cx| page.refuse("Mail", cx));
        },
    );
    act(
        cx,
        "14-settings-applications-filtered.png",
        &|window, cx| {
            application_page.update(cx, |page, cx| page.stop_recording(cx));
            window.click("items-filter", cx);
            window.input("ma", cx);
        },
    );
    act(cx, "15-settings-system-actions.png", &|window, cx| {
        choose_tab(window, cx, "system-actions");
    });
    act(cx, "16-settings-about.png", &|window, cx| {
        choose_tab(window, cx, "about");
    });
    act(cx, "17-settings-display-sound.png", &|window, cx| {
        choose_tab(window, cx, "display-sound");
    });
    act(cx, "17-settings-emoji.png", &|window, cx| {
        choose_tab(window, cx, "emoji");
    });
    act(cx, "17-settings-capture.png", &|window, cx| {
        choose_tab(window, cx, "capture");
    });
    act(
        cx,
        "26-settings-capture-commands.png",
        &capture_shots::scroll_to_commands,
    );
    act(cx, "17-settings-quicklinks.png", &|window, cx| {
        choose_tab(window, cx, "quicklinks");
    });
    act(cx, "18-settings-snippets.png", &|window, cx| {
        choose_tab(window, cx, "snippets");
    });
    for (index, tab) in downloads_extras::PAGES.into_iter().enumerate() {
        let name = format!("{}-settings-{}.png", 21 + index, tab.slug());
        act(cx, &name, &|window, cx| {
            choose_tab(window, cx, tab.slug());
        });
    }
    act(cx, "17-settings-island.png", &|window, cx| {
        choose_tab(window, cx, "island");
    });
    // The sidebar's search: what a query finds, a row and a section lit on their pages, and a
    // query that finds nothing.
    act(cx, "32-settings-search.png", &|window, cx| {
        window.press("cmd-f", cx);
        window.input("history", cx);
    });
    act(cx, "33-settings-search-row.png", &|window, cx| {
        window.click("settings-result-General/Search/Learned ranking", cx);
    });
    act(cx, "34-settings-search-section.png", &|window, cx| {
        window.press("escape", cx);
        window.input("links", cx);
        window.click("settings-result-About/Links/Links", cx);
    });
    act(cx, "35-settings-search-empty.png", &|window, cx| {
        window.press("escape", cx);
        window.input("zzqq", cx);
    });
    cx.update_window(window, |_, window, cx| window.press("escape", cx))
        .expect("the window is open");
    // Last: the restore confirmation stays open over the window.
    act(cx, "17-settings-backup.png", &|window, cx| {
        choose_tab(window, cx, "backup");
    });
    act(cx, "18-settings-backup-ready.png", &|_, cx| {
        backup
            .get()
            .expect("the Backup page was built")
            .update(cx, |view, cx| {
                view.prepared("Islandcast-Example.islandcast".into(), 12);
                view.finish(None, cx);
            });
    });
    cx.update_window(window, |_, window, cx| window.click("backup-restore", cx))
        .expect("the window is open");
    cx.advance_clock(Duration::from_millis(300));
    capture(cx, window, folder, "19-settings-backup-confirm.png");
}

/// Chooses a Settings page in the sidebar, wheeling the list until its row is on screen.
fn choose_tab(window: &mut Window, cx: &mut App, slug: &str) {
    let id = gpui_kit::SharedString::from(format!("settings-tab-{slug}"));
    // Far enough to reach either end; the list stops at its bounds.
    for wheel in [-4000.0, 4000.0] {
        if window.try_find(id.clone()).is_some_and(|row| row.visible()) {
            break;
        }
        window.scroll(
            "settings-sidebar",
            gpui_kit::ScrollDelta::Pixels(point(px(0.0), px(wheel))),
            cx,
        );
    }
    window.click(id, cx);
}

fn main() {
    let mut args = std::env::args().skip(1);
    let folder = args
        .next()
        .map_or_else(|| PathBuf::from("target/shots"), PathBuf::from);
    std::fs::create_dir_all(folder.join("motion")).expect("the folder can be made");
    let mut cx = context();
    let mode = args.next();
    if mode.as_deref() == Some("--keyboard-mouse") {
        keyboard_mouse::take(&mut cx, &folder);
        return;
    }
    if mode.as_deref() == Some("--window-management") {
        window_management_shots(&mut cx, &folder);
        return;
    }
    if mode.as_deref() == Some("--ai-usage") {
        ai_usage_shots(&mut cx, &folder);
        return;
    }
    if mode.as_deref() == Some("--island-pages") {
        island_pages::take(&mut cx, &folder);
        return;
    }
    cx.update(|cx| {
        use islandcast_core::launcher::system_action::SystemAction;
        use islandcast_ui::display_sound::shortcuts::Shortcuts;

        let shortcuts = Shortcuts::install(cx);
        shortcuts.update(cx, |view, cx| {
            view.set_chords([(SystemAction::VolumeUp, DEFAULT_SHORTCUT)].into(), cx);
        });
    });
    pill(&mut cx, &folder);
    downloads_extras::seed(&mut cx, &folder);

    let scene = launcher(&mut cx, palette());
    let (window, morph, view) = (scene.window, scene.morph, scene.view);
    // The app's glue keeps the surface as tall as the launcher; these shots mirror it.
    cx.update(|cx| {
        let morph = morph.clone();
        cx.observe(&view, move |view, cx| {
            let height = view.read(cx).panel_height();
            morph.update(cx, |morph, cx| morph.set_panel_height(height, cx));
        })
        .detach();
    });
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| view.present(window, cx));
        let height = view.read(cx).panel_height();
        morph.update(cx, |morph, cx| {
            morph.set_panel_height(height, cx);
            morph.open(cx);
        });
    })
    .expect("the window is open");

    // The grow, one frame per sixtieth of a second, then the states at rest.
    let frame = Duration::from_micros(16_667);
    let mut motion = 0;
    let mut record = |cx: &mut HeadlessAppContext, frames: usize| {
        for _ in 0..frames {
            capture(
                cx,
                window,
                &folder.join("motion"),
                &format!("{motion:03}.png"),
            );
            motion += 1;
            cx.advance_clock(frame);
        }
    };
    record(&mut cx, 5);
    capture(&mut cx, window, &folder, "02-growing.png");
    record(&mut cx, 22);
    capture(&mut cx, window, &folder, "03-open.png");

    let type_query = |cx: &mut HeadlessAppContext, query: &str, name: &str| {
        cx.update_window(window, |_, window, cx| {
            view.update(cx, |view, cx| view.present(window, cx));
            window.render_frame(cx);
            window.input(query, cx);
        })
        .expect("the window is open");
        capture(cx, window, &folder, name);
    };
    type_query(&mut cx, "sa", "04-results.png");
    cx.update_window(window, |_, window, cx| window.press("cmd-k", cx))
        .expect("the window is open");
    capture(&mut cx, window, &folder, "05-actions.png");
    type_query(&mut cx, "128*4+16", "06-calculator.png");
    type_query(&mut cx, "zzqqx", "07-empty.png");
    type_query(&mut cx, "", "08-open-again.png");
    type_query(&mut cx, "capture", "18-capture-commands.png");
    type_query(&mut cx, "record", "22-recording-commands.png");

    text_items::launcher(&mut cx, window, &view, &folder);

    type_query(&mut cx, "#4682B4", "17-color.png");
    type_query(&mut cx, "15 mi to km", "26-calculator-units.png");
    downloads_extras::screen(&mut cx, window, &view, &folder);
    downloads_extras::pill(&mut cx, &folder);

    // The shrink.
    cx.update_window(window, |_, _, cx| {
        morph.update(cx, |morph, cx| morph.close(cx))
    })
    .expect("the window is open");
    record(&mut cx, 12);

    settings(&mut cx, &folder, &view);
    keyboard_mouse::take(&mut cx, &folder);
    level_shots(&mut cx, &folder);
    window_management_shots(&mut cx, &folder);
    capture_shots::surfaces(&mut cx, &folder);
    clipboard::shots(&mut cx, &folder);
    island_pages::take(&mut cx, &folder);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| view.present(window, cx));
        morph.update(cx, |morph, cx| morph.open(cx));
    })
    .expect("the stage opens");
    cx.advance_clock(Duration::from_millis(300));
    type_query(&mut cx, "volume", "20-volume-commands.png");
    cx.update_window(window, |_, _, cx| {
        view.update(cx, |view, cx| {
            view.ask_volume(islandcast_core::display_sound::Fraction::HALF, images(), cx);
        });
    })
    .expect("the stage opens");
    capture(&mut cx, window, &folder, "21-volume-picker.png");
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| view.present(window, cx));
    })
    .expect("the launcher stage is open");
    emoji(&mut cx, window, &folder, &view);
}

fn display_sound_settings(window: &mut Window, cx: &mut App) -> AnyView {
    use islandcast_core::display_sound::{BrightnessControl, DisplayId, Screen, TapAvailability};
    use islandcast_ui::settings::display_sound::{Controls, DisplayRow, DisplaySound, Options};

    let row = |number, name: &str, built_in, value, control| {
        DisplayRow::preview(
            Screen {
                id: DisplayId {
                    number,
                    uuid: format!("SAMPLE-{number}"),
                },
                name: name.to_owned(),
                bounds: islandcast_core::Rect {
                    x: 0.0,
                    y: 0.0,
                    width: 1920.0,
                    height: 1080.0,
                },
                built_in,
            },
            value,
            control,
        )
    };
    let rows = vec![
        row(1, "Built-in Display", true, 0.6, BrightnessControl::System),
        row(2, "Studio Monitor", false, -0.1, BrightnessControl::Ddc),
        row(3, "Projector", false, 0.9, BrightnessControl::Software),
    ];
    let mut options = Options::default();
    options.tap = TapAvailability::Live;
    let controls = cx.new(|_| Controls::new(options, Some(rows)));
    cx.new(|cx| DisplaySound::new(controls, images(), window, cx))
        .into()
}

fn level_shots(cx: &mut HeadlessAppContext, folder: &Path) {
    use islandcast_core::display_sound::{
        BrightnessControl, BrightnessLevel, Fraction, Level, Switch,
    };
    use islandcast_ui::display_sound::{Feedback, Indicator, WIDTH};

    let width = WIDTH;
    let outline = Outline {
        x: 0.0,
        y: 0.0,
        width,
        height: PILL.1,
        radius: PILL.1 / 2.0,
    };
    let feedback = cx.update(|cx| cx.new(|_| Feedback::default()));
    let (window, _) = cx
        .update(|cx| {
            gpui_kit::open_window(options(STAGE), cx, |_, cx| {
                let indicator = cx.new(|_| Indicator::new(feedback.clone(), images()));
                let pill = cx.new(|_| Pill::new(|_| {}, |_| {}).with_level_indicator(indicator));
                cx.new(|_| Stage {
                    size: STAGE,
                    outline: Rc::new(Cell::new(outline)),
                    surface: pill.into(),
                    surface_size: (width, PILL.1),
                    window_buttons: None,
                })
            })
        })
        .expect("the stage opens");
    cx.simulate_window_scale_factor_change(window, 2.0);
    for (name, level) in [
        (
            "18-brightness-indicator.png",
            Level::Brightness {
                level: BrightnessLevel::new(-0.15, BrightnessControl::Ddc, Switch::On),
            },
        ),
        (
            "19-volume-indicator.png",
            Level::Volume {
                volume: Some(Fraction::HALF),
                muted: false,
            },
        ),
    ] {
        cx.update(|cx| feedback.update(cx, |view, cx| view.level(Some(level), cx)));
        capture(cx, window, folder, name);
    }
}

/// Show the picker with synthetic pins and usage. No app, clipboard, or recorder is used.
fn emoji(
    cx: &mut HeadlessAppContext,
    window: AnyWindowHandle,
    folder: &Path,
    view: &Entity<Launcher>,
) {
    use islandcast_core::emoji::{Catalog, Library, Preferences, Usage};
    use islandcast_ui::emoji::Origin;

    let update = |cx: &mut HeadlessAppContext, act: &dyn Fn(&mut Window, &mut App)| {
        cx.update_window(window, |_, window, cx| {
            act(window, cx);
            window.render_frame(cx);
        })
        .expect("the launcher stage is open");
    };
    update(cx, &|window, cx| {
        view.update(cx, |view, cx| {
            view.open_emoji(Origin::Launcher, Some("Notes"), None, window, cx)
        });
    });
    capture(cx, window, folder, "18-emoji-loading.png");
    update(cx, &|_, cx| {
        view.update(cx, |view, cx| {
            view.init_emoji(
                Preferences::default(),
                Library {
                    pins: ["👋", "♥", "★"].map(str::to_owned).to_vec(),
                    usage: ["🐱", "🚀", "🎉", "🍣"]
                        .into_iter()
                        .enumerate()
                        .map(|(index, glyph)| Usage {
                            glyph: glyph.to_owned(),
                            count: 1,
                            last_used: 10 - index as i64,
                        })
                        .collect(),
                },
                cx,
            );
            view.set_emoji_catalog(Catalog::load(&[]), cx);
        });
    });
    capture(cx, window, folder, "19-emoji-browse.png");
    update(cx, &|window, cx| window.press("cmd-p", cx));
    capture(cx, window, folder, "20-emoji-categories.png");
    update(cx, &|window, cx| window.press("escape", cx));
    update(cx, &|window, cx| window.input("hand waving", cx));
    capture(cx, window, folder, "21-emoji-search.png");
    update(cx, &|window, cx| window.press("cmd-k", cx));
    capture(cx, window, folder, "22-emoji-actions.png");
    update(cx, &|window, cx| window.press("escape", cx));
    update(cx, &|window, cx| window.press("escape", cx));
    update(cx, &|window, cx| window.input("quuxxyz", cx));
    capture(cx, window, folder, "23-emoji-empty.png");
}

/// Renders the feature with synthetic preferences and entries, without scanning installed apps.
fn window_management_shots(cx: &mut HeadlessAppContext, folder: &Path) {
    use islandcast_core::launcher::index::Entry;
    use islandcast_core::window_management::{
        ActionId, BuiltIn, CustomSize, Settings as PlacementSettings, Shortcut, SizeDraft,
    };
    use islandcast_ui::settings::window_management::{Values, WindowManagement};

    let custom = CustomSize {
        id: "00000000-0000-4000-8000-000000000001"
            .parse()
            .expect("a fixture UUID"),
        draft: SizeDraft {
            name: "Wide Center".into(),
            ..Default::default()
        },
    };
    let mut index = Index::new(Vec::new(), command::entries());
    index.replace_kind(
        Kind::WindowCommand,
        BuiltIn::ALL
            .into_iter()
            .map(|command| {
                let mut entry = Entry::new(
                    ActionId::BuiltIn(command).to_string(),
                    command.title(),
                    Kind::WindowCommand,
                );
                if command == BuiltIn::Center {
                    entry.shortcut_keycaps = DEFAULT_SHORTCUT.keycaps();
                }
                entry
            })
            .chain([Entry::new(
                ActionId::Custom(custom.id).to_string(),
                custom.draft.name.clone(),
                Kind::WindowCommand,
            )])
            .collect(),
    );
    let Scene {
        window,
        morph,
        view,
    } = launcher(cx, (Palette::new(index), HashSet::new()));
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| view.present(window, cx));
        morph.update(cx, |morph, cx| morph.open(cx));
    })
    .expect("the launcher stage is open");
    cx.advance_clock(Duration::from_millis(400));
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.input("window management", cx);
    })
    .expect("the launcher stage is open");
    capture(cx, window, folder, "17-window-management-launcher.png");

    let (window, _) = cx
        .update(|cx| {
            gpui_kit::open_window(options(WINDOW), cx, move |window, cx| {
                let values = Values::new(
                    PlacementSettings {
                        enabled: true,
                        gap: 8,
                        ..Default::default()
                    },
                    vec![custom],
                    vec![(
                        ActionId::BuiltIn(BuiltIn::LeftHalf),
                        Shortcut::Chord(DEFAULT_SHORTCUT),
                    )],
                )
                .with_reference(|| Some((1440., 900.)));
                let pane = cx.new(|cx| WindowManagement::new(view, values, images(), window, cx));
                cx.new(|cx| {
                    let mut settings = Settings::new(
                        vec![(Tab::WindowManagement, pane.into())],
                        images(),
                        window,
                        cx,
                    );
                    settings.present(Some(Tab::WindowManagement), false, window, cx);
                    settings
                })
            })
        })
        .expect("the Settings stage opens");
    cx.simulate_window_scale_factor_change(window, 2.0);
    capture(cx, window, folder, "18-window-management-settings.png");
    cx.update_window(window, |_, window, cx| window.click("new-custom-size", cx))
        .expect("the Settings stage is open");
    cx.advance_clock(Duration::from_millis(500));
    capture(cx, window, folder, "19-window-management-editor.png");
}

/// The Agents page with four sample accounts, and its Settings page.
fn ai_usage_shots(cx: &mut HeadlessAppContext, folder: &Path) {
    use islandcast_core::ai_usage::{Account, Cache, Error, Provider, Report, Window as Quota};
    use islandcast_ui::ai_usage::Page;
    use islandcast_ui::ai_usage::settings::AccountsSettings;

    const NOW: i64 = 1_796_000_000;
    let quota = |label: &str, used: f64, minutes: i64, resets_in: i64| Quota {
        period_type: label.to_lowercase(),
        label: label.into(),
        used_percent: used,
        remaining_percent: 100.0 - used,
        starts_at: None,
        resets_at: Some(NOW + resets_in),
        minutes: Some(minutes),
    };
    let report = |plan: &str, windows: Vec<Quota>| Report {
        binary_path: String::new(),
        observed_at: NOW - 120,
        plan: Some(plan.into()),
        windows,
    };
    let mut accounts = vec![
        Account::new(Provider::Claude, "Personal", "", ""),
        Account::new(Provider::Claude, "Work", "", "~/.claude-work"),
        Account::new(Provider::Codex, "", "", ""),
        Account::new(Provider::Antigravity, "", "", ""),
    ];
    accounts[1].pinned = true;
    let mut cache = Cache::default();
    let results = [
        Ok(report(
            "max",
            vec![
                quota("5-hour", 20.0, 300, 3 * 3_600),
                quota("Weekly", 35.0, 10_080, 4 * 86_400),
            ],
        )),
        Ok(report(
            "pro",
            vec![
                quota("5-hour", 85.0, 300, 2 * 3_600),
                quota("Weekly", 100.0, 10_080, 86_400),
            ],
        )),
        Ok(report(
            "plus",
            vec![quota("Weekly", 22.0, 10_080, 6 * 86_400)],
        )),
        Err(Error::Missing("binary not found: agy".into())),
    ];
    for (account, result) in accounts.iter().zip(results) {
        cache.record(account.id, result, NOW - 120);
    }

    let Scene {
        window,
        morph,
        view,
    } = launcher(cx, palette());
    cx.update_window(window, |_, window, cx| {
        let page = cx.new(|_| Page::new(accounts.clone(), cache, || NOW as f64));
        view.update(cx, |view, cx| {
            view.present(window, cx);
            view.show_page_closed_by_escape(page.into(), cx);
        });
        let height = view.read(cx).panel_height();
        morph.update(cx, |morph, cx| {
            morph.set_panel_height(height, cx);
            morph.open(cx);
        });
    })
    .expect("the launcher stage is open");
    cx.advance_clock(Duration::from_millis(400));
    capture(cx, window, folder, "24-ai-usage-page.png");

    let (window, _) = cx
        .update(|cx| {
            gpui_kit::open_window(options(WINDOW), cx, move |window, cx| {
                let pane = cx.new(|cx| AccountsSettings::new(accounts, window, cx));
                cx.new(|cx| {
                    let mut settings =
                        Settings::new(vec![(Tab::AiUsage, pane.into())], images(), window, cx);
                    settings.present(Some(Tab::AiUsage), false, window, cx);
                    settings
                })
            })
        })
        .expect("the Settings stage opens");
    cx.simulate_window_scale_factor_change(window, 2.0);
    capture(cx, window, folder, "25-ai-usage-settings.png");
}

/// A fixed diagnostics snapshot. Rendering the example does not need a tap or an HID client.
fn hyper_snapshot(expanded: bool) -> Snapshot {
    let preferences = Preferences {
        key: PhysicalKey::CapsLock,
        quick_press: QuickPress::Escape,
        secure_input_compatibility: true,
        ..Preferences::default()
    };
    let takeover = Takeover {
        keyboards: vec!["External keyboard".into()],
        likely_apps: vec!["Keyboard Utility".into()],
    };
    Snapshot {
        preferences,
        status: Status::Active,
        takeover: expanded.then(|| takeover.clone()),
        diagnostics: expanded.then(|| Diagnostics {
            active_key: Some(PhysicalKey::CapsLock),
            event_tap_enabled: Some(true),
            run_loop_source_valid: Some(true),
            accessibility_granted: true,
            input_monitoring_granted: true,
            remapped_keyboards: vec!["Built-in keyboard".into()],
            conflicting_apps: vec![ConflictingApp {
                name: "Keyboard Utility".into(),
                severity: Severity::Warning,
            }],
            karabiner_virtual_keyboards: vec!["Karabiner DriverKit VirtualHIDKeyboard".into()],
            karabiner_conflict: true,
            caps_lock_mapping_conflicts: vec!["All keyboards".into()],
            takeover: Some(takeover.clone()),
            keyboard_taps: vec![KeyboardTap {
                app_name: "Keyboard Utility".into(),
                is_slow: true,
            }],
            secure_input_compatibility_active: true,
            secure_input: Some(SecureInput {
                reported_owner: Some("Password Manager".into()),
                owner_is_login_window: false,
                likely_owners: vec!["Terminal".into()],
            }),
        }),
    }
}
