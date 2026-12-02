use std::collections::BTreeMap;
use std::fs::{self, File, FileTimes};
use std::io;
use std::path::{Component, Path};
use std::thread;
use std::time::{Duration, Instant};

use rusqlite::backup::{Backup, StepResult};
use rusqlite::{Connection, OpenFlags};

use super::{Error, MANIFEST};
use crate::launcher::{ranking, stored};
use crate::settings::valid_json_file;
use crate::text_items::quicklinks::Quicklinks;
use crate::window_management::WindowStore;
use crate::{archives, bluetooth, hyper_key};

const WINDOW_DATABASE: &str = "window-management.sqlite3";

const DATABASES: &[(&str, &str)] = &[
    ("capture.sqlite3", "recent_colors"),
    ("clipboard.sqlite3", "items"),
    ("Clipboard/clipboard.sqlite3", "items"),
    ("display-sound.sqlite3", "toggles"),
    ("downloads-extras.sqlite3", "feature_records"),
    ("emoji.sqlite3", "pins"),
    ("keyboard-mouse.sqlite3", "keyboard_mouse_settings"),
    ("quicklinks.sqlite3", "quicklinks"),
    (WINDOW_DATABASE, "shortcuts"),
];
// Transcription sharing preferences stay on this Mac and are never accepted from an archive.
const JSON: &[&str] = &[
    stored::FILE_NAME,
    ranking::FILE_NAME,
    hyper_key::PREFERENCES_FILE_NAME,
    archives::SETTINGS_FILE_NAME,
    bluetooth::SETTINGS_FILE_NAME,
];
const DIRECTORIES: &[&str] = &["images", "Clipboard/images", "Snippets"];

pub(super) fn allows(path: &Path, directory: bool) -> bool {
    if directory {
        return DIRECTORIES.iter().any(|name| path == Path::new(name))
            || path == Path::new("Clipboard");
    }
    if database(path).is_some() || JSON.iter().any(|name| path == Path::new(name)) {
        return true;
    }
    path.parent()
        .zip(path.file_name().and_then(|name| name.to_str()))
        .is_some_and(|(parent, name)| match parent.to_str() {
            Some("images" | "Clipboard/images") => image_name(name),
            Some("Snippets") => {
                !name.starts_with('.')
                    && Path::new(name)
                        .extension()
                        .is_some_and(|ext| ext.eq_ignore_ascii_case("md"))
            }
            _ => false,
        })
}

fn image_name(name: &str) -> bool {
    name.strip_prefix("clip-")
        .and_then(|name| name.strip_suffix(".png"))
        .is_some_and(|name| !name.is_empty() && name.bytes().all(|b| b.is_ascii_alphanumeric()))
}

fn database(path: &Path) -> Option<&'static str> {
    DATABASES
        .iter()
        .find_map(|(name, table)| (path == Path::new(name)).then_some(*table))
}

/// The staged counts, and how many clipboard images were missing and left out.
pub(super) fn snapshot(
    data: &Path,
    bundle: &Path,
) -> Result<(BTreeMap<String, usize>, usize), Error> {
    let mut counts = BTreeMap::new();
    for &(name, _) in DATABASES {
        let path = Path::new(name);
        let source = data.join(path);
        if regular(data, path)? {
            let destination = bundle.join(path);
            write_parent(&destination)?;
            snapshot_database(&source, &destination, name)?;
            counts.insert(name.into(), 1);
        }
    }
    for &name in JSON {
        let path = Path::new(name);
        if regular(data, path)? {
            stage_json(&data.join(path), &bundle.join(path), name)?;
            validate_json(&bundle.join(path), name)?;
            counts.insert(name.into(), 1);
        }
    }
    for &name in DIRECTORIES {
        let directory = data.join(name);
        if !is_directory(data, Path::new(name))? {
            continue;
        }
        let destination = bundle.join(name);
        fs::create_dir_all(&destination).map_err(|error| Error::Write(name.into(), error))?;
        let mut count = 0;
        for entry in read_dir(&directory)? {
            let entry = entry.map_err(|error| Error::Read(name.into(), error))?;
            let relative = Path::new(name).join(entry.file_name());
            if allows(&relative, false) && regular(data, &relative)? {
                copy(&entry.path(), &bundle.join(relative))?;
                count += 1;
            }
        }
        counts.insert(name.into(), count);
    }
    let skipped = drop_missing_clipboard_images(bundle)?;
    Ok((counts, skipped))
}

fn snapshot_database(source: &Path, destination: &Path, name: &str) -> Result<(), Error> {
    let failed = |error| Error::Database(name.into(), error);
    let source = read_only(source).map_err(failed)?;
    // Pin the read snapshot so repeated writes on another connection cannot restart the copy.
    source
        .execute_batch("BEGIN; SELECT count(*) FROM sqlite_schema;")
        .map_err(failed)?;
    let mut destination = Connection::open(destination).map_err(failed)?;
    {
        let backup = Backup::new(&source, &mut destination).map_err(failed)?;
        let started = Instant::now();
        loop {
            match backup.step(1024).map_err(failed)? {
                StepResult::Done => break,
                StepResult::More => thread::yield_now(),
                _ if started.elapsed() < Duration::from_secs(5) => {
                    thread::sleep(Duration::from_millis(25));
                }
                _ => return Err(Error::Busy(name.into())),
            }
        }
    }
    // A snapshot must travel as one file even when the source uses WAL.
    destination
        .pragma_update(None, "journal_mode", "DELETE")
        .map_err(failed)?;
    Ok(())
}

pub(super) fn validate(bundle: &Path) -> Result<BTreeMap<String, usize>, Error> {
    let mut counts = BTreeMap::new();
    visit_bundle(bundle, Path::new(""), &mut counts)?;
    check_clipboard_images(bundle).map_err(|_| Error::Damaged)?;
    Ok(counts)
}

fn visit_bundle(
    bundle: &Path,
    relative: &Path,
    counts: &mut BTreeMap<String, usize>,
) -> Result<(), Error> {
    let directory = bundle.join(relative);
    for entry in fs::read_dir(directory).map_err(|_| Error::Damaged)? {
        let entry = entry.map_err(|_| Error::Damaged)?;
        let kind = entry.file_type().map_err(|_| Error::Damaged)?;
        let path = relative.join(entry.file_name());
        if kind.is_file() && path == Path::new(MANIFEST) {
            continue;
        }
        let name = path.to_str().ok_or(Error::Damaged)?;
        if kind.is_dir() && allows(&path, true) {
            if DIRECTORIES.contains(&name) {
                counts.entry(name.into()).or_default();
            }
            visit_bundle(bundle, &path, counts)?;
        } else if kind.is_file() && allows(&path, false) {
            if let Some(table) = database(&path) {
                validate_database(&entry.path(), name, table)?;
                counts.insert(name.into(), 1);
            } else if JSON.contains(&name) {
                validate_json(&entry.path(), name)?;
                counts.insert(name.into(), 1);
            } else {
                let key = relative.to_str().ok_or(Error::Damaged)?;
                *counts.entry(key.into()).or_default() += 1;
            }
        } else {
            return Err(Error::Damaged);
        }
    }
    Ok(())
}

fn read_only(path: &Path) -> rusqlite::Result<Connection> {
    let connection = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    connection.pragma_update(None, "trusted_schema", false)?;
    Ok(connection)
}

fn validate_database(path: &Path, name: &str, table: &str) -> Result<(), Error> {
    let connection = read_only(path).map_err(|_| Error::Damaged)?;
    let has_table: bool = connection
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name = ?1 AND type = 'table')",
            [table],
            |row| row.get(0),
        )
        .map_err(|_| Error::Damaged)?;
    let integrity: String = connection
        .pragma_query_value(None, "integrity_check", |row| row.get(0))
        .map_err(|_| Error::Damaged)?;
    if !has_table || integrity != "ok" {
        return Err(Error::Damaged);
    }
    if table == "quicklinks" {
        Quicklinks::validate_backup(&connection).map_err(|_| Error::Damaged)?;
    } else if name == WINDOW_DATABASE {
        WindowStore::read_backup(connection).map_err(|_| Error::Damaged)?;
    }
    Ok(())
}

/// Stages a settings file as is, or, when a value in it does not read, as the app reads it, so
/// that value costs only itself here too; restore still checks the staged file strictly.
fn stage_json(source: &Path, destination: &Path, name: &str) -> Result<(), Error> {
    copy(source, destination)?;
    let normalise: fn(&str) -> String = match name {
        stored::FILE_NAME => |text| stored::Stored::from_json(text).to_json(),
        hyper_key::PREFERENCES_FILE_NAME => {
            |text| hyper_key::Preferences::from_json(text).to_json()
        }
        _ => return Ok(()),
    };
    if validate_json(destination, name).is_ok() {
        return Ok(());
    }
    let bytes = fs::read(destination).map_err(|error| Error::Read(name.into(), error))?;
    fs::write(destination, normalise(&String::from_utf8_lossy(&bytes)))
        .map_err(|error| Error::Write(name.into(), error))
}

fn validate_json(path: &Path, name: &str) -> Result<(), Error> {
    let bytes = fs::read(path).map_err(|error| Error::Read(name.into(), error))?;
    if valid_json_file(name, &bytes) {
        Ok(())
    } else {
        Err(Error::Damaged)
    }
}

const CLIPBOARD_DATABASES: [&str; 2] = ["clipboard.sqlite3", "Clipboard/clipboard.sqlite3"];

/// The image names the staged clipboard history refers to without carrying the image.
fn missing_clipboard_images(connection: &Connection, path: &Path) -> rusqlite::Result<Vec<String>> {
    let images = path.with_file_name("images");
    let mut statement = connection.prepare("SELECT DISTINCT value FROM items WHERE kind = 2")?;
    let names = statement.query_map([], |row| row.get::<_, String>(0))?;
    let mut missing = Vec::new();
    for name in names {
        let name = name?;
        if !image_name(&name) || !images.join(&name).is_file() {
            missing.push(name);
        }
    }
    Ok(missing)
}

/// An image that is gone costs only its own clip, as in Tinycast's export; the rest of the
/// backup still goes out. Returns how many clips were left out.
fn drop_missing_clipboard_images(bundle: &Path) -> Result<usize, Error> {
    let mut skipped = 0;
    for name in CLIPBOARD_DATABASES {
        let path = bundle.join(name);
        if !path.is_file() {
            continue;
        }
        let failed = |error| Error::Database(name.into(), error);
        let connection = Connection::open(&path).map_err(failed)?;
        let missing = missing_clipboard_images(&connection, &path).map_err(failed)?;
        if missing.is_empty() {
            continue;
        }
        for image in &missing {
            skipped += connection
                .execute("DELETE FROM items WHERE kind = 2 AND value = ?1", [image])
                .map_err(failed)?;
            // The history's own trigger queues the file for deletion, which a restore must not do.
            connection
                .execute("DELETE FROM deleted_images WHERE name = ?1", [image])
                .map_err(failed)?;
        }
        // Leave nothing of the removed rows in free pages.
        connection.execute_batch("VACUUM").map_err(failed)?;
    }
    Ok(skipped)
}

fn check_clipboard_images(bundle: &Path) -> Result<(), Error> {
    for name in CLIPBOARD_DATABASES {
        let path = bundle.join(name);
        if !path.is_file() {
            continue;
        }
        let failed = |error| Error::Database(name.into(), error);
        let connection = read_only(&path).map_err(failed)?;
        if let Some(image) = missing_clipboard_images(&connection, &path)
            .map_err(failed)?
            .pop()
        {
            return Err(Error::Read(
                image,
                io::Error::other("a clipboard image is missing"),
            ));
        }
    }
    Ok(())
}

pub(super) fn prepare_install(bundle: &Path, data: &Path, install: &Path) -> Result<(), Error> {
    // Install assets before databases, then settings and launcher learning. The replacement is
    // private until the complete tree is swapped into place.
    for &name in DIRECTORIES {
        let source = bundle.join(name);
        if source.is_dir() {
            install_tree(&source, &install.join(installed_path(bundle, name)))?;
        }
    }
    for name in DATABASES
        .iter()
        .map(|(name, _)| *name)
        .chain(JSON.iter().copied())
    {
        let source = bundle.join(name);
        if source.is_file() {
            if name == WINDOW_DATABASE {
                let connection = read_only(&source).map_err(|_| Error::Damaged)?;
                let records = WindowStore::read_backup(connection).map_err(|_| Error::Damaged)?;
                let failed = |error| Error::Write(name.into(), io::Error::other(error));
                let mut store = WindowStore::open(install).map_err(failed)?;
                store.import_backup(&records).map_err(failed)?;
            } else {
                install_tree(&source, &install.join(installed_path(bundle, name)))?;
            }
        }
    }
    preserve(data, install, Path::new(""))
}

/// Where an archived path is installed. The app opens clipboard history only in `Clipboard`, so
/// an older archive's history at the top level moves there; an archive that has both keeps the
/// `Clipboard` copy.
fn installed_path<'a>(bundle: &Path, name: &'a str) -> &'a str {
    let moved = match name {
        "clipboard.sqlite3" => "Clipboard/clipboard.sqlite3",
        "images" => "Clipboard/images",
        _ => return name,
    };
    if bundle.join("Clipboard/clipboard.sqlite3").is_file() {
        name
    } else {
        moved
    }
}

fn preserve(data: &Path, install: &Path, relative: &Path) -> Result<(), Error> {
    let source = data.join(relative);
    let entries = match fs::read_dir(&source) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(Error::Read(relative.display().to_string(), error)),
    };
    for entry in entries {
        let entry = entry.map_err(|error| Error::Read(relative.display().to_string(), error))?;
        let name = entry.file_name();
        let path = relative.join(&name);
        let kind = entry
            .file_type()
            .map_err(|error| Error::Read(path.display().to_string(), error))?;
        if allows(&path, true) && kind.is_dir() {
            preserve(data, install, &path)?;
        } else if kind.is_symlink() && path.starts_with("Snippets") {
            // The archive excludes links. Preserve them unless an archived entry takes the path.
            let destination = install.join(path);
            if !destination
                .try_exists()
                .map_err(|error| Error::Read(destination.display().to_string(), error))?
            {
                install_tree(&entry.path(), &destination)?;
            }
        } else if !managed(&path) {
            install_tree(&entry.path(), &install.join(path))?;
        }
    }
    Ok(())
}

fn managed(path: &Path) -> bool {
    allows(path, false)
        || allows(path, true)
        || [
            super::INCOMPLETE,
            super::restore::INSTALLED,
            "images/.thumbnails",
            "Clipboard/images/.thumbnails",
            "Snippets/.islandcast-snippets.lock",
        ]
        .iter()
        .any(|name| path == Path::new(name))
        || ["-wal", "-shm", "-journal"].iter().any(|suffix| {
            path.to_str()
                .and_then(|name| name.strip_suffix(suffix))
                .is_some_and(|name| database(Path::new(name)).is_some())
        })
}

fn install_tree(source: &Path, destination: &Path) -> Result<(), Error> {
    let name = destination
        .file_name()
        .unwrap_or_default()
        .to_string_lossy();
    let failed = |error| Error::Write(name.to_string(), error);
    let kind = fs::symlink_metadata(source).map_err(failed)?.file_type();
    if kind.is_dir() {
        fs::create_dir_all(destination).map_err(failed)?;
        for entry in read_dir(source)? {
            let entry = entry.map_err(failed)?;
            install_tree(&entry.path(), &destination.join(entry.file_name()))?;
        }
    } else {
        write_parent(destination)?;
        // Both trees share a volume. Existing files are moved by directory swap, so linking keeps
        // unrelated data and large clipboard snapshots without a second copy.
        if kind.is_file() {
            fs::hard_link(source, destination).map_err(failed)?;
        } else if kind.is_symlink() {
            #[cfg(unix)]
            std::os::unix::fs::symlink(fs::read_link(source).map_err(failed)?, destination)
                .map_err(failed)?;
            #[cfg(not(unix))]
            return Err(failed(io::Error::other("symbolic links are unsupported")));
        } else {
            return Err(failed(io::Error::other("unsupported file type")));
        }
    }
    Ok(())
}

fn regular(root: &Path, path: &Path) -> Result<bool, Error> {
    file_type(root, path).map(|kind| kind.is_some_and(|kind| kind.is_file()))
}

fn is_directory(root: &Path, path: &Path) -> Result<bool, Error> {
    file_type(root, path).map(|kind| kind.is_some_and(|kind| kind.is_dir()))
}

fn file_type(root: &Path, path: &Path) -> Result<Option<fs::FileType>, Error> {
    let mut current = root.to_path_buf();
    let mut parts = path.components().peekable();
    while let Some(Component::Normal(part)) = parts.next() {
        current.push(part);
        match fs::symlink_metadata(&current) {
            Ok(metadata) if parts.peek().is_none() && !metadata.is_symlink() => {
                return Ok(Some(metadata.file_type()));
            }
            Ok(metadata) if metadata.is_dir() => {}
            Ok(_) => return Ok(None),
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(Error::Read(path.display().to_string(), error)),
        }
    }
    Ok(None)
}

fn copy(source: &Path, destination: &Path) -> Result<(), Error> {
    let name = source.file_name().unwrap_or_default().to_string_lossy();
    let failed_to_read = |error| Error::Read(name.to_string(), error);
    let failed_to_write = |error| Error::Write(name.to_string(), error);
    let mut input = File::open(source).map_err(failed_to_read)?;
    let before = input.metadata().map_err(failed_to_read)?;
    let mut output = File::create(destination).map_err(failed_to_write)?;
    let written = io::copy(&mut input, &mut output).map_err(failed_to_write)?;
    let after = input.metadata().map_err(failed_to_read)?;
    if written != before.len() || after.len() != before.len() {
        return Err(Error::Busy(name.into_owned()));
    }
    if let Ok(modified) = before.modified() {
        if after.modified().is_ok_and(|after| after != modified) {
            return Err(Error::Busy(name.into_owned()));
        }
        output
            .set_times(FileTimes::new().set_modified(modified))
            .map_err(failed_to_write)?;
    }
    Ok(())
}

fn write_parent(path: &Path) -> Result<(), Error> {
    let parent = path.parent().ok_or(Error::Damaged)?;
    fs::create_dir_all(parent).map_err(|error| Error::Write(parent.display().to_string(), error))
}

fn read_dir(path: &Path) -> Result<fs::ReadDir, Error> {
    fs::read_dir(path).map_err(|error| Error::Read(path.display().to_string(), error))
}
