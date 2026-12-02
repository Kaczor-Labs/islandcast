// Ported from Tinycast v0.17.0 (c2690533874e22df6bef89e8288b2e4e246bc258), AGPL-3.0-or-later.
// Tinycast/Features/FileSearch/Service/FileIndexSnapshot.swift.

//! The on-disk file index format, independent of how the bytes are read.

use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{self, BufWriter, Write};
use std::ops::{Deref, Range};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use tempfile::NamedTempFile;

use super::{Policy, name_mask};

const MAGIC: &[u8; 8] = b"ICFILES3";
const HEADER: usize = 48;
const ROW_SIZE: usize = 13;
const FOLDER_SIZE: usize = 12;
const NAME_RECORD: usize = 12;

/// A validated index header and its backing bytes, with rows decoded on demand.
#[derive(Debug)]
pub struct Snapshot<B> {
    data: B,
    roots: usize,
    rows: usize,
    names: usize,
    folders: usize,
    folder_offset: usize,
    name_offset: usize,
    bytes_offset: usize,
    event: u64,
    built_at: u64,
}

/// Controls whether a valid on-disk snapshot can be reused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum BuildMode {
    /// Rebuilds when no compatible snapshot is available.
    IfNeeded,
    /// Rebuilds even when the current snapshot is valid.
    Force,
}

/// Holds a current snapshot or a validated replacement awaiting publication.
#[derive(Debug)]
pub struct PreparedSnapshot<B> {
    snapshot: Snapshot<B>,
    replacement: Option<(NamedTempFile, PathBuf)>,
}

impl<B: Deref<Target = [u8]>> PreparedSnapshot<B> {
    /// Opens a compatible snapshot or builds and validates a same-volume replacement.
    ///
    /// The reader can map or read the bytes. The build callback must wait for the producer
    /// to succeed before returning. The current file is untouched until commit.
    ///
    /// # Errors
    ///
    /// Returns an error if the replacement cannot be staged, built, read, or validated.
    pub fn prepare(
        path: &Path,
        policy: &Policy,
        mode: BuildMode,
        read: impl Fn(&Path) -> io::Result<B>,
        build: impl FnOnce(&Path) -> io::Result<()>,
    ) -> io::Result<Self> {
        if mode == BuildMode::IfNeeded
            && let Ok(bytes) = read(path)
            && let Some(snapshot) = Snapshot::parse(bytes, policy)
        {
            return Ok(Self {
                snapshot,
                replacement: None,
            });
        }

        let folder = path
            .parent()
            .filter(|folder| !folder.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        fs::create_dir_all(folder)?;
        let staging = NamedTempFile::new_in(folder)?;
        build(staging.path())?;
        let snapshot = Snapshot::parse(read(staging.path())?, policy)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "invalid file index"))?;
        Ok(Self {
            snapshot,
            replacement: Some((staging, path.to_owned())),
        })
    }

    /// Publishes a replacement by rename and returns its already-open snapshot.
    ///
    /// Callers synchronize this step with cancellation and other builds for the same path.
    ///
    /// # Errors
    ///
    /// Returns an error if the rename fails.
    pub fn commit(self) -> io::Result<Snapshot<B>> {
        if let Some((staging, path)) = self.replacement {
            staging.persist(path)?;
        }
        Ok(self.snapshot)
    }
}

/// A decoded file or directory row.
#[derive(Clone, Copy, Debug, Default)]
#[non_exhaustive]
pub struct Row {
    /// Index into the interned name table.
    pub name: u32,
    /// Modification time of a file in Unix seconds.
    pub modified: u32,
    /// Index of the parent in the directory table.
    pub parent: u32,
    first_child: u32,
    child_count: u32,
    /// Index in the directory table, if this is a directory.
    pub folder: Option<usize>,
    /// Path preference used by search ranking.
    pub prior: i32,
}

/// One crawler entry to encode in the snapshot.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Child {
    /// Name relative to the containing directory.
    pub name: String,
    /// Whether this entry can have children.
    pub directory: bool,
    /// Modification time in Unix seconds.
    pub modified: u32,
    /// Path preference used by search ranking.
    pub prior: i32,
}

impl Row {
    /// Returns whether the row describes a directory.
    pub fn directory(self) -> bool {
        self.folder.is_some()
    }
}

impl<B: Deref<Target = [u8]>> Snapshot<B> {
    /// Checks the format version, policy and section bounds of immutable backing bytes.
    pub fn parse(data: B, policy: &Policy) -> Option<Self> {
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

    /// Returns the event recorded before the crawl started.
    pub fn event(&self) -> u64 {
        self.event
    }

    /// Returns the snapshot creation time in Unix seconds.
    pub fn built_at(&self) -> u64 {
        self.built_at
    }

    /// Returns the row range excluding scope roots.
    pub fn entries(&self) -> Range<usize> {
        self.roots..self.rows
    }
    /// Returns the range of interned name IDs.
    pub fn name_ids(&self) -> Range<usize> {
        0..self.names
    }

    /// Returns the number of folders, including scope roots.
    pub fn folder_count(&self) -> usize {
        self.folders
    }

    /// Reads a row and checks its name and folder references.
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

    /// Returns the rows of a directory’s immediate children.
    pub fn children(&self, index: usize, row: Row) -> Range<usize> {
        let Some(folder) = row.folder.filter(|&folder| folder < self.folders) else {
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

    /// Returns the search mask for an ID from [`Self::name_ids`].
    ///
    /// # Panics
    ///
    /// Panics if the ID is outside the name table.
    pub fn name_mask(&self, id: usize) -> u64 {
        assert!(
            id < self.names,
            "name ID {id} exceeds the table of {} names",
            self.names
        );
        u64_at(&self.data, self.name_offset + id * NAME_RECORD + 4)
    }
    /// Reads a nonempty UTF-8 name from the intern table.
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

    /// Reads the scope roots, rejecting inconsistent rows and relative paths.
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

    /// Reconstructs a path while checking each component and parent reference.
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

    /// Finds a path in the snapshot using the crawler’s sorted directory listings.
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

/// Writes an index from the crawler’s sorted listings to a staging path.
///
/// # Errors
///
/// Returns an error if the snapshot exceeds the format limits or writing fails.
pub fn write(
    path: &Path,
    policy: &Policy,
    roots: &[PathBuf],
    listings: HashMap<PathBuf, Vec<Child>>,
    event: u64,
) -> io::Result<()> {
    write_at(path, policy, roots, listings, event, || {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs()
    })
}

fn write_at(
    path: &Path,
    policy: &Policy,
    roots: &[PathBuf],
    mut listings: HashMap<PathBuf, Vec<Child>>,
    event: u64,
    built_at: impl FnOnce() -> u64,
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
    let built_at = built_at();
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
    use crate::file_search::Preferences;
    use std::fs;

    #[test]
    fn an_old_snapshot_rebuilds_and_a_current_snapshot_is_reused() {
        let folder = tempfile::tempdir().unwrap();
        let root = PathBuf::from("/search");
        let path = folder.path().join("index.bin");
        let policy = Policy::new(&Preferences::default(), root.clone());
        write_at(
            &path,
            &policy,
            std::slice::from_ref(&root),
            HashMap::new(),
            5,
            || 100,
        )
        .unwrap();
        let mut legacy = fs::read(&path).unwrap();
        legacy[..8].copy_from_slice(b"ICFILES2");
        fs::write(&path, &legacy).unwrap();

        let next = PreparedSnapshot::prepare(
            &path,
            &policy,
            BuildMode::IfNeeded,
            |path| fs::read(path),
            |staging| {
                assert_eq!(fs::read(&path).unwrap(), legacy);
                write_at(staging, &policy, &[root], HashMap::new(), 10, || 200)
            },
        )
        .unwrap();
        assert_eq!(fs::read(&path).unwrap(), legacy);
        assert_eq!(next.commit().unwrap().event(), 10);

        let current = PreparedSnapshot::prepare(
            &path,
            &policy,
            BuildMode::IfNeeded,
            |path| fs::read(path),
            |_| panic!("the current snapshot can be reused"),
        )
        .unwrap()
        .commit()
        .unwrap();
        assert_eq!((current.event(), current.built_at()), (10, 200));
    }

    #[test]
    fn a_helper_crash_or_invalid_output_keeps_the_last_valid_snapshot() {
        let folder = tempfile::tempdir().unwrap();
        let root = PathBuf::from("/search");
        let roots = std::slice::from_ref(&root);
        let path = folder.path().join("index.bin");
        let policy = Policy::new(&Preferences::default(), root.clone());
        write_at(&path, &policy, roots, HashMap::new(), 5, || 100).unwrap();
        let previous = fs::read(&path).unwrap();
        for failure in [io::ErrorKind::BrokenPipe, io::ErrorKind::InvalidData] {
            let update = PreparedSnapshot::prepare(
                &path,
                &policy,
                BuildMode::Force,
                |path| fs::read(path),
                |staging| {
                    if failure == io::ErrorKind::BrokenPipe {
                        write_at(staging, &policy, roots, HashMap::new(), 10, || 200)?;
                        return Err(failure.into());
                    }
                    fs::write(staging, b"incomplete snapshot")
                },
            );
            assert_eq!(update.unwrap_err().kind(), failure);
            assert_eq!(fs::read(&path).unwrap(), previous);
            assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 1);
        }
    }

    #[test]
    fn ordinary_rows_are_compact_and_bad_sections_are_rejected_on_open() {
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
        let snapshot = Snapshot::parse(bytes.as_slice(), &policy).unwrap();
        assert_eq!(snapshot.path(1), Some(root.join(name)));

        bytes[HEADER + ROW_SIZE..][..4].copy_from_slice(&u32::MAX.to_le_bytes());
        let snapshot = Snapshot::parse(bytes.as_slice(), &policy).unwrap();
        assert!(snapshot.row(1).is_none());

        bytes[44..48].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(Snapshot::parse(bytes.as_slice(), &policy).is_none());
    }
}
