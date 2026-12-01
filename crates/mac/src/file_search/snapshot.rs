// Ported from Tinycast v0.17.0 (c2690533874e22df6bef89e8288b2e4e246bc258), AGPL-3.0-or-later.
// Tinycast/Features/FileSearch/Service/FileIndexSnapshot.swift.

use std::collections::HashMap;
use std::fs::File;
use std::io::{self, BufWriter, Write};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use islandcast_core::file_search::{Policy, name_mask};
use memmap2::Mmap;

use super::crawler::Child;

const MAGIC: &[u8; 8] = b"ICFILES2";
const HEADER: usize = 48;
const ROW_SIZE: usize = 24;
const NAME_RECORD: usize = 12;

pub(super) struct Snapshot {
    data: Mmap,
    roots: usize,
    rows: usize,
    names: usize,
    name_offset: usize,
    bytes_offset: usize,
    pub event: u64,
    pub built_at: u64,
}

#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Row {
    pub name: u32,
    pub modified: u32,
    pub parent: u32,
    pub first_child: u32,
    pub child_count: u32,
    pub directory: bool,
    pub prior: i32,
}

impl Row {
    pub fn children(self) -> Range<usize> {
        let start = self.first_child as usize;
        start..start + self.child_count as usize
    }
}

impl Snapshot {
    pub fn open(path: &Path, policy: &Policy) -> Option<Self> {
        let file = File::open(path).ok()?;
        // SAFETY: index files are app-owned and replaced by atomic rename. No writer edits
        // the inode read by an existing mapping.
        let data = unsafe { Mmap::map(&file) }.ok()?;
        if data.len() < HEADER || &data[..8] != MAGIC || u64_at(&data, 8) != fingerprint(policy) {
            return None;
        }
        let event = u64_at(&data, 16);
        let built_at = u64_at(&data, 24);
        let roots = u32_at(&data, 32) as usize;
        let rows = u32_at(&data, 36) as usize;
        let names = u32_at(&data, 40) as usize;
        let name_offset = HEADER.checked_add(rows.checked_mul(ROW_SIZE)?)?;
        let bytes_offset = name_offset.checked_add(names.checked_mul(NAME_RECORD)?)?;
        if roots == 0 || roots > rows || names == 0 || bytes_offset > data.len() {
            return None;
        }
        let snapshot = Self {
            data,
            roots,
            rows,
            names,
            name_offset,
            bytes_offset,
            event,
            built_at,
        };
        snapshot.valid().then_some(snapshot)
    }

    fn valid(&self) -> bool {
        let mut previous_end = 0;
        for id in 0..self.names {
            let end = self.name_end(id);
            if end <= previous_end || self.bytes_offset + end > self.data.len() {
                return false;
            }
            previous_end = end;
        }
        (0..self.rows).all(|index| {
            let row = self.row(index);
            (row.name as usize) < self.names
                && row.children().end <= self.rows
                && (index < self.roots || (row.parent as usize) < index)
                && (row.child_count == 0 || row.children().start > index)
        })
    }

    pub fn entries(&self) -> Range<usize> {
        self.roots..self.rows
    }
    pub fn name_ids(&self) -> Range<usize> {
        0..self.names
    }

    pub fn row(&self, index: usize) -> Row {
        let offset = HEADER + index * ROW_SIZE;
        let flags = self.data[offset + 20];
        Row {
            name: u32_at(&self.data, offset),
            modified: u32_at(&self.data, offset + 4),
            parent: u32_at(&self.data, offset + 8),
            first_child: u32_at(&self.data, offset + 12),
            child_count: u32_at(&self.data, offset + 16),
            directory: flags & 1 != 0,
            prior: i32::from((flags >> 1) & 3),
        }
    }

    fn name_end(&self, id: usize) -> usize {
        u32_at(&self.data, self.name_offset + id * NAME_RECORD) as usize
    }

    pub fn name_mask(&self, id: usize) -> u64 {
        u64_at(&self.data, self.name_offset + id * NAME_RECORD + 4)
    }
    pub fn name(&self, id: u32) -> &str {
        let id = id as usize;
        let start = if id == 0 { 0 } else { self.name_end(id - 1) };
        let end = self.name_end(id);
        std::str::from_utf8(&self.data[self.bytes_offset + start..self.bytes_offset + end])
            .unwrap_or("")
    }

    pub fn roots(&self) -> Vec<PathBuf> {
        (0..self.roots)
            .map(|index| PathBuf::from(self.name(self.row(index).name)))
            .collect()
    }

    pub fn path(&self, mut index: usize) -> PathBuf {
        let mut names = Vec::new();
        while index >= self.roots {
            let row = self.row(index);
            names.push(self.name(row.name));
            index = row.parent as usize;
        }
        let mut path = PathBuf::from(self.name(self.row(index).name));
        path.extend(names.into_iter().rev());
        path
    }

    pub fn find(&self, path: &Path) -> Option<usize> {
        let (mut index, tail) = (0..self.roots).find_map(|root| {
            path.strip_prefix(self.name(self.row(root).name))
                .ok()
                .map(|tail| (root, tail))
        })?;
        for component in tail.iter() {
            let entries = self.row(index).children();
            let mut lower = entries.start;
            let mut upper = entries.end;
            while lower < upper {
                let at = (lower + upper) / 2;
                if self.name(self.row(at).name).as_bytes() < component.as_encoded_bytes() {
                    lower = at + 1;
                } else {
                    upper = at;
                }
            }
            if lower == entries.end
                || self.name(self.row(lower).name).as_bytes() != component.as_encoded_bytes()
            {
                return None;
            }
            index = lower;
        }
        Some(index)
    }
}

#[derive(Default)]
struct Layout {
    ids: HashMap<String, u32>,
    names: Vec<u8>,
    ends: Vec<(u32, u64)>,
    rows: Vec<Row>,
}

impl Layout {
    fn append(&mut self, name: String, mut row: Row) -> io::Result<usize> {
        row.name = if let Some(id) = self.ids.get(&name) {
            *id
        } else {
            let id = narrow(self.ends.len())?;
            self.names.extend_from_slice(name.as_bytes());
            self.ends
                .push((narrow(self.names.len())?, name_mask(&name)));
            self.ids.insert(name, id);
            id
        };
        let index = self.rows.len();
        self.rows.push(row);
        Ok(index)
    }
}

pub(super) fn write(
    path: &Path,
    policy: &Policy,
    roots: &[PathBuf],
    mut listings: HashMap<PathBuf, Vec<Child>>,
    event: u64,
) -> io::Result<()> {
    let mut layout = Layout::default();
    let mut pending = Vec::new();
    for root in roots {
        let name = root.to_string_lossy().into_owned();
        let index = layout.append(
            name,
            Row {
                directory: true,
                prior: policy.prior(root),
                ..Row::default()
            },
        )?;
        pending.push((root.clone(), index));
    }
    pending.reverse();
    while let Some((folder, index)) = pending.pop() {
        let Some(children) = listings.remove(&folder) else {
            continue;
        };
        let start = layout.rows.len();
        layout.rows[index].first_child = narrow(start)?;
        layout.rows[index].child_count = narrow(children.len())?;
        for child in children {
            let path = folder.join(&child.name);
            let entry = layout.append(
                child.name,
                Row {
                    modified: child.modified,
                    parent: narrow(index)?,
                    directory: child.directory,
                    prior: child.prior,
                    ..Row::default()
                },
            )?;
            if child.directory {
                pending.push((path, entry));
            }
        }
    }
    let mut output = BufWriter::new(File::create(path)?);
    let built_at = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    output.write_all(MAGIC)?;
    for value in [fingerprint(policy), event, built_at] {
        output.write_all(&value.to_le_bytes())?;
    }
    for value in [
        narrow(roots.len())?,
        narrow(layout.rows.len())?,
        narrow(layout.ends.len())?,
        0,
    ] {
        output.write_all(&value.to_le_bytes())?;
    }
    for row in layout.rows {
        for value in [
            row.name,
            row.modified,
            row.parent,
            row.first_child,
            row.child_count,
        ] {
            output.write_all(&value.to_le_bytes())?;
        }
        let flags = u8::from(row.directory) | ((row.prior as u8) << 1);
        output.write_all(&[flags, 0, 0, 0])?;
    }
    for (end, mask) in layout.ends {
        output.write_all(&end.to_le_bytes())?;
        output.write_all(&mask.to_le_bytes())?;
    }
    output.write_all(&layout.names)?;
    output.flush()
}

fn fingerprint(policy: &Policy) -> u64 {
    // A stable fingerprint also invalidates a snapshot when the compiled defaults change.
    let bytes = serde_json::to_vec(policy).unwrap_or_default();
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(*byte)).wrapping_mul(0x100_0000_01b3)
    })
}

fn narrow(value: usize) -> io::Result<u32> {
    u32::try_from(value).map_err(|_| io::Error::other("file index exceeds its format limits"))
}

fn u32_at(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes(
        bytes[offset..][..4]
            .try_into()
            .expect("validated index offset"),
    )
}

fn u64_at(bytes: &[u8], offset: usize) -> u64 {
    u64::from_le_bytes(
        bytes[offset..][..8]
            .try_into()
            .expect("validated index offset"),
    )
}
