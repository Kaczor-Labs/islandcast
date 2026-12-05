#![deny(clippy::undocumented_unsafe_blocks)]

use std::cell::RefCell;
use std::process::ExitCode;
use std::rc::Rc;

use gio::prelude::*;
use islandcast_linux::ipc::{Server, socket_path_from_env};
use islandcast_linux_ui::app::IslandApp;
use islandcast_linux_ui::settings_store::{RendererChoice, load_settings, settings_path};

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut cli_renderer: Option<&str> = None;
    let mut idx = 0;
    while idx < args.len() {
        match args[idx].as_str() {
            "--version" | "-V" => {
                println!("islandcast-ui {}", env!("CARGO_PKG_VERSION"));
                return ExitCode::SUCCESS;
            }
            "--help" | "-h" => {
                println!(
                    "islandcast-ui {}\n\nUsage: islandcast-ui [--renderer cairo|ngl] [--version] [--help]",
                    env!("CARGO_PKG_VERSION")
                );
                return ExitCode::SUCCESS;
            }
            "--renderer" => {
                let Some(val) = args.get(idx + 1).map(String::as_str) else {
                    eprintln!("islandcast-ui: --renderer requires cairo or ngl");
                    return ExitCode::from(2);
                };
                if val != "cairo" && val != "ngl" {
                    eprintln!("islandcast-ui: unsupported renderer '{val}' (use cairo or ngl)");
                    return ExitCode::from(2);
                }
                cli_renderer = Some(val);
                idx += 2;
                continue;
            }
            other => {
                eprintln!("islandcast-ui: unknown argument '{other}' (try --help)");
                return ExitCode::from(2);
            }
        }
    }

    let saved = settings_path()
        .map(|p| load_settings(&p))
        .unwrap_or_default();
    let chosen_renderer = cli_renderer
        .map(str::to_owned)
        .or_else(|| std::env::var("GSK_RENDERER").ok().filter(|v| !v.is_empty()))
        .unwrap_or_else(|| match saved.renderer {
            RendererChoice::Cairo => "cairo".to_owned(),
            RendererChoice::Ngl => "ngl".to_owned(),
        });
    let is_cairo = chosen_renderer == "cairo";

    // SAFETY: single-threaded, before GTK or any library reads the environment.
    unsafe {
        std::env::set_var("GSK_RENDERER", &chosen_renderer);
        std::env::set_var("GTK_THEME", "Default:dark");
    }

    if std::env::var_os("WAYLAND_DISPLAY").is_none_or(|v| v.is_empty()) {
        eprintln!("islandcast-ui: WAYLAND_DISPLAY is not set");
        return ExitCode::FAILURE;
    }

    if let Err(err) = gtk4::init() {
        eprintln!("islandcast-ui: gtk::init failed: {err}");
        return ExitCode::FAILURE;
    }

    if !gtk4_layer_shell::is_supported() {
        eprintln!("islandcast-ui: zwlr_layer_shell_v1 is not supported by this compositor");
        return ExitCode::FAILURE;
    }

    let Some(sock_path) = socket_path_from_env() else {
        eprintln!(
            "islandcast-ui: neither XDG_RUNTIME_DIR, XDG_STATE_HOME nor HOME is an absolute path"
        );
        return ExitCode::FAILURE;
    };

    let server = match Server::bind(&sock_path) {
        Ok(server) => server,
        Err(err) => {
            eprintln!("islandcast-ui: cannot bind {}: {err}", sock_path.display());
            return ExitCode::FAILURE;
        }
    };

    let app = gtk4::Application::builder()
        .application_id("dev.kaczorlabs.islandcast")
        .flags(gio::ApplicationFlags::NON_UNIQUE)
        .build();

    let server_cell = RefCell::new(Some(server));
    let runtime_cell: Rc<RefCell<Option<Rc<IslandApp>>>> = Rc::new(RefCell::new(None));
    let init_failed = Rc::new(RefCell::new(false));

    let runtime_activate = runtime_cell.clone();
    let failed_activate = init_failed.clone();
    app.connect_activate(move |gtk_app| {
        if runtime_activate.borrow().is_some() {
            return;
        }
        let Some(server) = server_cell.borrow_mut().take() else {
            return;
        };
        match IslandApp::start(gtk_app, server, is_cairo) {
            Ok(instance) => {
                *runtime_activate.borrow_mut() = Some(instance);
            }
            Err(err) => {
                eprintln!("islandcast-ui: {err}");
                *failed_activate.borrow_mut() = true;
                gtk_app.quit();
            }
        }
    });

    let runtime_shutdown = runtime_cell.clone();
    app.connect_shutdown(move |_| {
        runtime_shutdown.borrow_mut().take();
    });

    let app_term = app.clone();
    islandcast_linux_ui::sources::glib_sources::unix_signal_add_local(libc::SIGTERM, move || {
        app_term.quit();
        glib::ControlFlow::Break
    });
    let app_int = app.clone();
    islandcast_linux_ui::sources::glib_sources::unix_signal_add_local(libc::SIGINT, move || {
        app_int.quit();
        glib::ControlFlow::Break
    });

    let code = app.run_with_args::<&str>(&[]);
    if *init_failed.borrow() || code != glib::ExitCode::SUCCESS {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}
