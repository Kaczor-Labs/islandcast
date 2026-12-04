// Ported from Tinycast, Archives/Model/{ArchiveListing,ArchiveSafety}.swift,
// fa0347111a49e004c6fe2ea2f0491eb41c5d1b1b, AGPL-3.0-or-later.

use std::collections::HashMap;
use std::io::{BufRead, Read};
use std::mem::size_of;

use serde::Deserialize;
use serde::de::{SeqAccess, Visitor};
use unicode_normalization::UnicodeNormalization;

use super::{Engine, Error};

const MAX_RETAINED: usize = 8 << 20;
const MAX_RECORD: usize = 256 << 10;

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
    retained: usize,
}

impl Listing {
    fn push(&mut self, item: Item) -> Result<(), Error> {
        retain(
            &mut self.retained,
            item.path.capacity()
                + item.hard_link.as_ref().map_or(0, String::capacity)
                + 2 * size_of::<Item>(),
        )?;
        self.entries.push(item);
        Ok(())
    }
}

fn retain(total: &mut usize, bytes: usize) -> Result<(), Error> {
    *total = total
        .checked_add(bytes)
        .filter(|&sum| sum <= MAX_RETAINED)
        .ok_or(Error::Listing)?;
    Ok(())
}

#[cfg(test)]
pub(super) fn validate(engine: Engine, output: &str, size: u64) -> Result<(), Error> {
    validate_reader(engine, output.as_bytes(), size)
}

pub(super) fn validate_reader(
    engine: Engine,
    mut output: impl BufRead,
    size: u64,
) -> Result<(), Error> {
    let mut listing = match engine {
        Engine::HatchZip => hatchzip(&mut output)?,
        Engine::Bsdtar => bsdtar(&mut output)?,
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

    // An explicit item carries its kind. An implicit folder only carries its spelling.
    struct PathEntry<'a> {
        kind: Option<(bool, bool)>,
        original: Option<&'a str>,
    }
    let mut paths: HashMap<String, PathEntry<'_>> = HashMap::new();
    for item in &mut listing.entries {
        let path = safe_path(&item.path)?;
        let key = fold(&path);
        let kind = (item.directory, item.symlink || item.hard_link.is_some());
        if let Some(entry) = paths.get(&key) {
            if entry.kind != Some(kind) || kind.1 {
                return Err(Error::Unsafe(format!(
                    "{} is listed twice as different items.",
                    item.path
                )));
            }
        } else {
            retain(
                &mut listing.retained,
                key.capacity() + 2 * size_of::<(String, PathEntry<'_>)>(),
            )?;
            paths.insert(
                key,
                PathEntry {
                    kind: Some(kind),
                    original: None,
                },
            );
        }
        item.path = path;
    }
    for item in &listing.entries {
        if let Some(target) = &item.hard_link {
            let target = fold(&safe_path(target)?);
            if prefixes(&target).any(|prefix| {
                paths
                    .get(prefix)
                    .is_some_and(|entry| entry.kind.is_some_and(|kind| kind.1))
            }) {
                return Err(Error::Unsafe(format!(
                    "{} is inside a linked folder.",
                    item.path
                )));
            }
        }
        let folded = fold(&item.path);
        for (prefix, key) in prefixes(&item.path).zip(prefixes(&folded)) {
            let Some(entry) = paths.get_mut(key) else {
                retain(
                    &mut listing.retained,
                    key.len() + 2 * size_of::<(String, PathEntry<'_>)>(),
                )?;
                paths.insert(
                    key.to_owned(),
                    PathEntry {
                        kind: None,
                        original: Some(prefix),
                    },
                );
                continue;
            };
            if prefix != item.path
                && let Some((directory, link)) = entry.kind
            {
                if link {
                    return Err(Error::Unsafe(format!(
                        "{} is inside a linked folder.",
                        item.path
                    )));
                }
                if !directory {
                    return Err(Error::Unsafe(format!(
                        "{prefix} is both a file and a folder."
                    )));
                }
            }
            if let Some(other) = entry.original.replace(prefix)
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

fn line<'a>(output: &mut impl BufRead, record: &'a mut String) -> Result<Option<&'a str>, Error> {
    record.clear();
    let length = output
        .take((MAX_RECORD + 1) as u64)
        .read_line(record)
        .map_err(|_| Error::Listing)?;
    if length > MAX_RECORD {
        return Err(Error::Listing);
    }
    Ok((length != 0).then(|| {
        record.strip_suffix('\n').map_or(record.as_str(), |line| {
            line.strip_suffix('\r').unwrap_or(line)
        })
    }))
}

fn hatchzip(output: &mut impl BufRead) -> Result<Listing, Error> {
    let mut listing = Listing::default();
    let mut record = String::new();
    let mut first = true;
    while let Some(line) = line(output, &mut record)? {
        let header = std::mem::replace(&mut first, false);
        if line.starts_with(|character: char| character.is_ascii_digit()) {
            let mut parts = line.split(", ");
            if let (Some(count), Some(expanded), Some(compressed), None) =
                (parts.next(), parts.next(), parts.next(), parts.next())
                && count
                    .split_whitespace()
                    .next()
                    .and_then(|n| n.parse::<usize>().ok())
                    == Some(listing.entries.len())
                && let Some(expanded) = expanded.strip_suffix(" uncompressed")
                && output.fill_buf()?.is_empty()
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
        if header && size.trim() == "Size" && path == "Name" {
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
        listing.push(item)?;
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

fn bsdtar(output: &mut impl BufRead) -> Result<Listing, Error> {
    let mut listing = Listing::default();
    let mut record = String::new();
    while let Some(line) = line(output, &mut record)? {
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
        listing.push(Item {
            path: path.to_owned(),
            size,
            directory: mode.starts_with('d'),
            symlink,
            hard_link,
        })?;
    }
    Ok(listing)
}

fn lsar(output: impl Read) -> Result<Listing, Error> {
    #[derive(Deserialize)]
    struct Document {
        #[serde(rename = "lsarContents")]
        contents: Entries,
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
    struct Entries(Listing);

    impl<'de> Deserialize<'de> for Entries {
        fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
            struct Contents;

            impl<'de> Visitor<'de> for Contents {
                type Value = Entries;

                fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                    formatter.write_str("archive entries")
                }

                fn visit_seq<A: SeqAccess<'de>>(
                    self,
                    mut sequence: A,
                ) -> Result<Entries, A::Error> {
                    let mut listing = Listing::default();
                    while let Some(entry) = sequence.next_element::<Entry>()? {
                        listing
                            .push(Item {
                                path: entry.path,
                                size: entry.size.unwrap_or_default(),
                                directory: set(entry.directory),
                                symlink: set(entry.link),
                                hard_link: None,
                            })
                            .map_err(serde::de::Error::custom)?;
                    }
                    Ok(Entries(listing))
                }
            }

            deserializer.deserialize_seq(Contents)
        }
    }

    fn set(flag: Option<Flag>) -> bool {
        match flag {
            Some(Flag::Bool(value)) => value,
            Some(Flag::Int(value)) => value != 0,
            None => false,
        }
    }

    let document: Document = serde_json::from_reader(JsonStrings {
        reader: output,
        length: None,
        escaped: false,
    })
    .map_err(|_| Error::Listing)?;
    Ok(document.contents.0)
}

// Bound the JSON reader's scratch buffer even when one string spans multiple reads.
struct JsonStrings<R> {
    reader: R,
    length: Option<usize>,
    escaped: bool,
}

impl<R: Read> Read for JsonStrings<R> {
    fn read(&mut self, bytes: &mut [u8]) -> std::io::Result<usize> {
        let count = self.reader.read(bytes)?;
        for &byte in &bytes[..count] {
            match self.length {
                Some(_) if byte == b'"' && !self.escaped => self.length = None,
                Some(length) if length == MAX_RECORD => {
                    return Err(std::io::ErrorKind::InvalidData.into());
                }
                Some(length) => {
                    self.length = Some(length + 1);
                    self.escaped = byte == b'\\' && !self.escaped;
                }
                None if byte == b'"' => self.length = Some(0),
                None => {}
            }
        }
        Ok(count)
    }
}
