use std::cell::RefCell;
use std::process::ExitCode;
use std::rc::Rc;

use gio::prelude::*;
use islandcast_linux::ipc::{Server, socket_path_from_env};
use islandcast_linux_ui::app::IslandApp;

fn main() -> ExitCode {
    if std::env::args().nth(1).as_deref() == Some("--version") {
        println!("islandcast-ui {}", env!("CARGO_PKG_VERSION"));
        return ExitCode::SUCCESS;
    }

    let is_cairo = std::env::var_os("GSK_RENDERER")
        .map(|v| v == "cairo")
        .unwrap_or(true);

    // SAFETY: single-threaded, before GTK or any library reads the environment.
    unsafe {
        if std::env::var_os("GSK_RENDERER").is_none() {
            std::env::set_var("GSK_RENDERER", "cairo");
        }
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
