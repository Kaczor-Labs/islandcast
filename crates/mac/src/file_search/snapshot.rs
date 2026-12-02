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

const MAGIC: &[u8; 8] = b"ICFILES3";
const HEADER: usize = 48;
const ROW_SIZE: usize = 13;
const FOLDER_SIZE: usize = 12;
const NAME_RECORD: usize = 12;

pub(super) struct Snapshot {
    data: Mmap,
    roots: usize,
    rows: usize,
    names: usize,
    folders: usize,
    folder_offset: usize,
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
    pub folder: Option<usize>,
    pub prior: i32,
}

impl Row {
    pub fn directory(self) -> bool {
        self.folder.is_some()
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
        let folders = u32_at(&data, 44) as usize;
        let folder_offset = HEADER.checked_add(rows.checked_mul(ROW_SIZE)?)?;
        let name_offset = folder_offset.checked_add(folders.checked_mul(FOLDER_SIZE)?)?;
        let bytes_offset = name_offset.checked_add(names.checked_mul(NAME_RECORD)?)?;
        if roots == 0
            || roots > folders
            || folders > rows
            || names == 0
            || names > rows
            || bytes_offset >= data.len()
            || u32_at(&data, name_offset + (names - 1) * NAME_RECORD) as usize
                != data.len() - bytes_offset
        {
            return None;
        }
        Some(Self {
            data,
            roots,
            rows,
            names,
            folders,
            folder_offset,
            name_offset,
            bytes_offset,
            event,
            built_at,
        })
    }

    pub fn entries(&self) -> Range<usize> {
        self.roots..self.rows
    }
    pub fn name_ids(&self) -> Range<usize> {
        0..self.names
    }

    pub fn folder_count(&self) -> usize {
        self.folders
    }

    pub fn row(&self, index: usize) -> Option<Row> {
        if index >= self.rows {
            return None;
        }
        let offset = HEADER + index * ROW_SIZE;
        let flags = self.data[offset + 12];
        let name = u32_at(&self.data, offset);
        let parent = u32_at(&self.data, offset + 4);
        let value = u32_at(&self.data, offset + 8);
        let folder = (flags & 1 != 0).then_some(value as usize);
        if name as usize >= self.names
            || parent as usize >= self.folders
            || folder.is_some_and(|folder| folder >= self.folders)
        {
            return None;
        }
        Some(Row {
            name,
            modified: if folder.is_some() { 0 } else { value },
            parent,
            folder,
            prior: i32::from((flags >> 1) & 3),
            ..Row::default()
        })
    }

    fn folder_row(&self, folder: usize) -> usize {
        u32_at(&self.data, self.folder_offset + folder * FOLDER_SIZE) as usize
    }

    pub fn children(&self, index: usize, row: Row) -> Range<usize> {
        let Some(folder) = row.folder else {
            return 0..0;
        };
        let offset = self.folder_offset + folder * FOLDER_SIZE;
        let start = u32_at(&self.data, offset + 4) as usize;
        let count = u32_at(&self.data, offset + 8) as usize;
        if self.folder_row(folder) == index
            && start > index
            && let Some(end) = start.checked_add(count)
            && end <= self.rows
        {
            return start..end;
        }
        0..0
    }

    fn name_end(&self, id: usize) -> usize {
        u32_at(&self.data, self.name_offset + id * NAME_RECORD) as usize
    }

    pub fn name_mask(&self, id: usize) -> u64 {
        u64_at(&self.data, self.name_offset + id * NAME_RECORD + 4)
    }
    pub fn name(&self, id: u32) -> Option<&str> {
        let id = id as usize;
        if id >= self.names {
            return None;
        }
        let start = if id == 0 { 0 } else { self.name_end(id - 1) };
        let end = self.name_end(id);
        let bytes = self.data[self.bytes_offset..].get(start..end)?;
        std::str::from_utf8(bytes)
            .ok()
            .filter(|name| !name.is_empty())
    }

    pub fn roots(&self) -> Option<Vec<PathBuf>> {
        (0..self.roots)
            .map(|index| {
                let row = self.row(index)?;
                let root = PathBuf::from(self.name(row.name)?);
                (row.folder == Some(index) && self.folder_row(index) == index && root.is_absolute())
                    .then_some(root)
            })
            .collect()
    }

    pub fn path(&self, mut index: usize) -> Option<PathBuf> {
        let mut names = Vec::new();
        while index >= self.roots {
            let row = self.row(index)?;
            let name = self.name(row.name)?;
            if Path::new(name).file_name()? != name {
                return None;
            }
            names.push(name);
            let parent = self.folder_row(row.parent as usize);
            if parent >= index || self.row(parent)?.folder != Some(row.parent as usize) {
                return None;
            }
            index = parent;
        }
        let mut path = PathBuf::from(self.name(self.row(index)?.name)?);
        if !path.is_absolute() {
            return None;
        }
        path.extend(names.into_iter().rev());
        Some(path)
    }

    pub fn find(&self, path: &Path) -> Option<usize> {
        let (mut index, tail) = (0..self.roots).find_map(|root| {
            path.strip_prefix(self.name(self.row(root)?.name)?)
                .ok()
                .map(|tail| (root, tail))
        })?;
        for component in tail.iter() {
            let entries = self.children(index, self.row(index)?);
            let mut lower = entries.start;
            let mut upper = entries.end;
            while lower < upper {
                let at = (lower + upper) / 2;
                if self.name(self.row(at)?.name)?.as_bytes() < component.as_encoded_bytes() {
                    lower = at + 1;
                } else {
                    upper = at;
                }
            }
            if lower == entries.end
                || self.name(self.row(lower)?.name)?.as_bytes() != component.as_encoded_bytes()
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
    folders: Vec<usize>,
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
        if row.directory() {
            row.folder = Some(self.folders.len());
            self.folders.push(index);
        }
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
                folder: Some(0),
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
                    parent: narrow(layout.rows[index].folder.expect("listed directory"))?,
                    folder: child.directory.then_some(0),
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
        narrow(layout.folders.len())?,
    ] {
        output.write_all(&value.to_le_bytes())?;
    }
    for row in &layout.rows {
        let value = match row.folder {
            Some(folder) => narrow(folder)?,
            None => row.modified,
        };
        for value in [row.name, row.parent, value] {
            output.write_all(&value.to_le_bytes())?;
        }
        let flags = u8::from(row.directory()) | ((row.prior as u8) << 1);
        output.write_all(&[flags])?;
    }
    for index in layout.folders {
        let row = layout.rows[index];
        for value in [narrow(index)?, row.first_child, row.child_count] {
            output.write_all(&value.to_le_bytes())?;
        }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ordinary_rows_are_compact_and_bad_sections_are_rejected_on_open() {
        use islandcast_core::file_search::Preferences;
        use std::fs;

        let fixture = tempfile::tempdir().unwrap();
        let root = fixture.path().to_owned();
        let path = root.join("index.bin");
        let policy = Policy::new(&Preferences::default(), root.clone());
        let name = "report";
        let listing = vec![Child {
            name: name.into(),
            directory: false,
            modified: 1,
            prior: 2,
        }];
        write(
            &path,
            &policy,
            std::slice::from_ref(&root),
            HashMap::from([(root.clone(), listing)]),
            0,
        )
        .unwrap();

        let mut bytes = fs::read(&path).unwrap();
        assert_eq!(
            bytes.len(),
            HEADER + 2 * 13 + FOLDER_SIZE + 2 * NAME_RECORD + root.as_os_str().len() + name.len()
        );
        let snapshot = Snapshot::open(&path, &policy).unwrap();
        assert_eq!(snapshot.path(1), Some(root.join(name)));
        drop(snapshot);

        bytes[HEADER + ROW_SIZE..][..4].copy_from_slice(&u32::MAX.to_le_bytes());
        fs::write(&path, &bytes).unwrap();
        let snapshot = Snapshot::open(&path, &policy).unwrap();
        assert!(snapshot.row(1).is_none());
        drop(snapshot);

        bytes[44..48].copy_from_slice(&u32::MAX.to_le_bytes());
        fs::write(&path, bytes).unwrap();
        assert!(Snapshot::open(&path, &policy).is_none());
    }
}
