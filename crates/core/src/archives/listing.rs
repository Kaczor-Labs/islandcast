// Ported from Tinycast, Archives/Model/{ArchiveListing,ArchiveSafety}.swift,
// fa0347111a49e004c6fe2ea2f0491eb41c5d1b1b, AGPL-3.0-or-later.

use std::collections::{HashMap, HashSet};

use serde::Deserialize;
use unicode_normalization::UnicodeNormalization;

use super::{Engine, Error};

const EXPANSION_FLOOR: u64 = 5_000_000_000;
const EXPANSION_RATIO: u64 = 1000;

pub(super) fn output_blocks(size: u64) -> u64 {
    EXPANSION_FLOOR.max(size.saturating_mul(EXPANSION_RATIO)) / 1024
}

#[derive(Default)]
struct Item {
    path: String,
    size: u64,
    directory: bool,
    symlink: bool,
    hard_link: Option<String>,
}

#[derive(Default)]
struct Listing {
    entries: Vec<Item>,
    expanded: Option<u64>,
    compressed: Option<u64>,
}

pub(super) fn validate(engine: Engine, output: &str, size: u64) -> Result<(), Error> {
    let listing = match engine {
        Engine::HatchZip => hatchzip(output)?,
        Engine::Bsdtar => bsdtar(output)?,
        Engine::Unar => lsar(output)?,
        _ => return Err(Error::Listing),
    };
    let expanded = listing.expanded.unwrap_or_else(|| {
        listing
            .entries
            .iter()
            .fold(0u64, |total, item| total.saturating_add(item.size))
    });
    if expanded > EXPANSION_FLOOR
        && expanded / listing.compressed.unwrap_or(size).max(1) > EXPANSION_RATIO
    {
        return Err(Error::Unsafe(format!(
            "it would expand to {:.1} GB.",
            expanded as f64 / 1e9
        )));
    }

    let mut paths = Vec::with_capacity(listing.entries.len());
    let mut links = HashSet::new();
    let mut files = HashSet::new();
    // (folder, link) per output path. Repeated files are allowed, as a tar update writes them.
    let mut kinds = HashMap::new();
    for item in &listing.entries {
        let path = safe_path(&item.path)?;
        let key = fold(&path);
        let kind = (item.directory, item.symlink || item.hard_link.is_some());
        if let Some(other) = kinds.insert(key.clone(), kind)
            && (other != kind || kind.1)
        {
            return Err(Error::Unsafe(format!(
                "{} is listed twice as different items.",
                item.path
            )));
        }
        if kind.1 {
            links.insert(key);
        } else if !item.directory {
            files.insert(key);
        }
        paths.push(path);
    }
    let mut folded = HashMap::new();
    for (item, path) in listing.entries.iter().zip(paths) {
        if let Some(target) = &item.hard_link {
            let target = safe_path(target)?;
            if prefixes(&target).any(|prefix| links.contains(&fold(prefix))) {
                return Err(Error::Unsafe(format!(
                    "{} is inside a linked folder.",
                    item.path
                )));
            }
        }
        for prefix in prefixes(&path) {
            let key = fold(prefix);
            if prefix != path && files.contains(&key) {
                return Err(Error::Unsafe(format!(
                    "{prefix} is both a file and a folder."
                )));
            }
            if prefix != path && links.contains(&key) {
                return Err(Error::Unsafe(format!(
                    "{} is inside a linked folder.",
                    item.path
                )));
            }
            if let Some(other) = folded.insert(key, prefix.to_owned())
                && prefix != other
            {
                return Err(Error::Unsafe(format!(
                    "{other} and {prefix} differ only in case."
                )));
            }
        }
    }
    Ok(())
}

fn prefixes(path: &str) -> impl Iterator<Item = &str> {
    path.match_indices('/')
        .map(|(index, _)| &path[..index])
        .chain(std::iter::once(path))
}

fn fold(path: &str) -> String {
    path.nfc().flat_map(char::to_lowercase).collect()
}

fn safe_path(path: &str) -> Result<String, Error> {
    let normalized = path.replace('\\', "/");
    let bytes = normalized.as_bytes();
    let reason = if normalized.starts_with('/') {
        "is an absolute path."
    } else if matches!(bytes, [letter, b':', ..] if letter.is_ascii_alphabetic()) {
        "names a drive."
    } else if normalized.split('/').any(|part| part == "..") {
        "points outside the folder."
    } else {
        return Ok(normalized
            .split('/')
            .filter(|part| !part.is_empty() && *part != ".")
            .collect::<Vec<_>>()
            .join("/"));
    };
    Err(Error::Unsafe(format!("{path} {reason}")))
}

fn hatchzip(output: &str) -> Result<Listing, Error> {
    let mut listing = Listing::default();
    let mut lines = output.lines().enumerate().peekable();
    while let Some((index, line)) = lines.next() {
        if line.starts_with(|character: char| character.is_ascii_digit()) {
            let parts: Vec<_> = line.split(", ").collect();
            if let [count, expanded, compressed] = parts.as_slice()
                && count
                    .split_whitespace()
                    .next()
                    .and_then(|n| n.parse::<usize>().ok())
                    == Some(listing.entries.len())
                && let Some(expanded) = expanded.strip_suffix(" uncompressed")
                && lines.peek().is_none()
            {
                listing.expanded = byte_count(expanded);
                listing.compressed = byte_count(compressed);
                return Ok(listing);
            }
            return Err(Error::Listing);
        }
        let offset = line.char_indices().nth(10).ok_or(Error::Listing)?.0;
        let (size, path) = line.split_at(offset);
        let path = path
            .strip_prefix("  ")
            .filter(|path| !path.is_empty())
            .ok_or(Error::Listing)?;
        if index == 0 && size.trim() == "Size" && path == "Name" {
            continue;
        }
        let mut item = Item {
            size: byte_count(size.trim()).unwrap_or_default(),
            directory: path.ends_with('/'),
            ..Item::default()
        };
        let path = if let Some(path) = path.strip_suffix(" (symlink)") {
            item.symlink = true;
            path
        } else if let Some((path, target)) = path
            .strip_suffix(')')
            .and_then(|path| path.rsplit_once(" (link to "))
        {
            item.hard_link = Some(target.to_owned());
            path
        } else {
            path
        };
        item.path = path.to_owned();
        listing.entries.push(item);
    }
    Err(Error::Listing)
}

fn byte_count(text: &str) -> Option<u64> {
    let mut parts = text.split_whitespace();
    let count: f64 = parts.next()?.parse().ok()?;
    let factor = match parts.next()? {
        "B" => 1.,
        "KB" => 1e3,
        "MB" => 1e6,
        "GB" => 1e9,
        "TB" => 1e12,
        _ => return None,
    };
    Some((count * factor) as u64)
}

fn bsdtar(output: &str) -> Result<Listing, Error> {
    let mut listing = Listing::default();
    for line in output.lines() {
        let mut fields = line.trim_start();
        let mut mode = "";
        let mut size = 0;
        for index in 0..8 {
            let (value, remaining) = fields
                .split_once(char::is_whitespace)
                .ok_or(Error::Listing)?;
            fields = remaining.trim_start();
            match index {
                0 => mode = value,
                4 => size = value.parse().map_err(|_| Error::Listing)?,
                _ => {}
            }
        }
        let symlink = mode.starts_with('l');
        let (path, hard_link) = if symlink {
            (fields.split_once(" -> ").ok_or(Error::Listing)?.0, None)
        } else if let Some((path, target)) = fields.split_once(" link to ") {
            (path, Some(target.to_owned()))
        } else {
            (fields, None)
        };
        if path.is_empty() || !mode.starts_with(['-', 'd', 'l', 'h']) {
            return Err(Error::Listing);
        }
        listing.entries.push(Item {
            path: path.to_owned(),
            size,
            directory: mode.starts_with('d'),
            symlink,
            hard_link,
        });
    }
    Ok(listing)
}

fn lsar(output: &str) -> Result<Listing, Error> {
    #[derive(Deserialize)]
    struct Document {
        #[serde(rename = "lsarContents")]
        contents: Vec<Entry>,
    }
    #[derive(Deserialize)]
    struct Entry {
        #[serde(rename = "XADFileName")]
        path: String,
        // lsar prints null for a size it does not know; the source counts it as zero.
        #[serde(default, rename = "XADFileSize")]
        size: Option<u64>,
        #[serde(rename = "XADIsDirectory")]
        directory: Option<Flag>,
        #[serde(rename = "XADIsLink")]
        link: Option<Flag>,
    }
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Flag {
        Bool(bool),
        Int(i64),
    }
    let set = |flag: Option<Flag>| match flag {
        Some(Flag::Bool(value)) => value,
        Some(Flag::Int(value)) => value != 0,
        None => false,
    };
    let document: Document = serde_json::from_str(output).map_err(|_| Error::Listing)?;
    let entries = document
        .contents
        .into_iter()
        .map(|entry| Item {
            path: entry.path,
            size: entry.size.unwrap_or_default(),
            directory: set(entry.directory),
            symlink: set(entry.link),
            hard_link: None,
        })
        .collect();
    Ok(Listing {
        entries,
        ..Listing::default()
    })
}
