//! Native clipboard and Finder adapters.

mod board;
mod image;

pub use board::{MacBoard, capture_environment, file_kind, home_directory};
pub use image::{encode_capture, encode_finder_image, recognize};

mod access;

pub use access::{
    accessibility_granted, finder_accepts_image, finder_focus, request_accessibility,
};

mod keys;

pub use keys::{
    ClipboardMutation, KeyInput, KeyTap, MacPlainPaste, PlainPasteMenu, activate_history_target,
    deliver_finder_key, deliver_history_paste, front_app, front_finder, idle_duration, replay_key,
};

mod files;

pub(crate) use files::taildrop_finder_selection;

pub use files::{
    ClipboardPermission, FinderImage, FinderImageRead, MacPathReader, copy_path_target,
    finder_image_timestamp, open_file, open_permission_settings, read_finder_image, reveal_file,
    save_finder_image,
};

mod monitor;

pub use monitor::{CaptureEvent, HistoryMonitor, Polling, Session, after};

mod preview;

pub use preview::{
    ApplicationInfo, FileThumbnail, application_at, application_info, file_icon, file_thumbnail,
    image_size, owned_thumbnail, png_thumbnail,
};

mod hotkeys;
mod screen;

pub use hotkeys::CommandHotkeys;
pub use screen::{application_name, calendar, copied_label, file_type_name};
