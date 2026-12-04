// Ported from Tinycast, Archives/Model/{ArchiveCompression,ArchivePlacement}.swift
// and Archives/Service/ArchiveCompressor.swift, fa0347111a49e004c6fe2ea2f0491eb41c5d1b1b,
// AGPL-3.0-or-later. Compression naming and publishing derive from Vorssaint Utils,
// Sources/Vorssaint/Services/{Media/MediaSupport,Notch/NotchFileToolsSupport}.swift,
// faada18, GPL-3.0-or-later. Copyright (C) 2026 Vorssaint.

use std::collections::HashSet;
use std::fs;
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use rustix::fs::{CWD, RenameFlags, renameat_with};
use unicode_segmentation::UnicodeSegmentation;

use super::{Error, Format, name};

#[derive(Debug)]
pub struct CompressionPlan {
    pub(super) format: Format,
    pub(super) inputs: Vec<PathBuf>,
    pub(super) folder: PathBuf,
    stem: String,
    pub(super) keep_parent: bool,
    pub(super) zip_copies: bool,
}

impl CompressionPlan {
    pub fn new(format: Format, selection: Vec<PathBuf>) -> Result<Self, Error> {
        let mut seen = HashSet::new();
        let inputs: Vec<_> = selection
            .into_iter()
            .filter(|path| path.is_absolute())
            .filter(|path| seen.insert(path.clone()))
            .collect();
        let first = inputs.first().ok_or(Error::EmptySelection)?;
        if let Some(root) = inputs.iter().find(|path| path.parent().is_none()) {
            return Err(Error::NotCompressible(name(root)));
        }
        let folder = first.parent().ok_or(Error::EmptySelection)?.to_owned();
        if inputs.iter().any(|path| path.parent() != Some(&folder)) {
            return Err(Error::SeveralFolders);
        }

        let mut keep_parent = false;
        let mut zip_copies = inputs.len() > 1;
        for input in &inputs {
            let kind = fs::symlink_metadata(input)
                .map_err(|_| Error::NotCompressible(name(input)))?
                .file_type();
            if !kind.is_symlink() && !kind.is_dir() && !kind.is_file() {
                return Err(Error::NotCompressible(name(input)));
            }
            if inputs.len() == 1 {
                keep_parent = kind.is_dir();
                zip_copies = kind.is_symlink();
            }
        }
        rustix::fs::accessat(
            CWD,
            &folder,
            rustix::fs::Access::WRITE_OK,
            rustix::fs::AtFlags::EACCESS,
        )
        .map_err(|_| Error::NotWritable(name(&folder)))?;
        let stem = name(if inputs.len() == 1 { first } else { &folder });
        let stem = cut(&stem, 255 - format.extension().len() - 1 - 4).to_owned();
        Ok(Self {
            format,
            inputs,
            folder,
            stem,
            keep_parent,
            zip_copies,
        })
    }

    pub fn label(&self) -> String {
        format!("{}.{}", self.stem, self.format.extension())
    }

    pub(super) fn publish(&self, staged: &Path, move_item: MoveItem) -> io::Result<PathBuf> {
        publish(
            staged,
            &self.folder,
            &self.stem,
            &format!(".{}", self.format.extension()),
            move_item,
        )
    }
}

pub(super) type MoveItem = fn(&Path, &Path) -> io::Result<()>;

pub(super) fn exclusive(from: &Path, to: &Path) -> io::Result<()> {
    renameat_with(CWD, from, CWD, to, RenameFlags::NOREPLACE).map_err(Into::into)
}

pub(super) fn place(
    staging: &Path,
    folder: &Path,
    stem: &str,
    move_item: MoveItem,
) -> io::Result<Option<PathBuf>> {
    let mut entries = fs::read_dir(staging)?;
    let Some(first) = entries.next().transpose()? else {
        return Ok(None);
    };
    if entries.next().transpose()?.is_none() {
        let item = first.path();
        let name = name(&item);
        let (base, suffix) = name
            .rfind('.')
            .filter(|&dot| dot > 0)
            .map_or((name.as_str(), ""), |dot| name.split_at(dot));
        return publish(&item, folder, base, suffix, move_item).map(Some);
    }
    // Let mkdir apply the process umask without changing it for other threads.
    let probe = tempfile::Builder::new()
        .permissions(fs::Permissions::from_mode(0o755))
        .tempdir_in(staging)?;
    let result_mode = probe.path().metadata()?.permissions().mode() & 0o755;
    probe.close()?;

    let original = staging.metadata()?.permissions();
    if original.mode() & 0o777 == result_mode {
        return publish(staging, folder, stem, "", move_item).map(Some);
    }
    fs::set_permissions(staging, fs::Permissions::from_mode(result_mode))?;
    let result = publish(staging, folder, stem, "", move_item);
    if result.is_err() {
        fs::set_permissions(staging, original)?;
    }
    result.map(Some)
}

fn publish(
    staged: &Path,
    folder: &Path,
    base: &str,
    suffix: &str,
    move_item: MoveItem,
) -> io::Result<PathBuf> {
    for number in 1u64.. {
        let counter = if number == 1 {
            String::new()
        } else {
            format!(" {number}")
        };
        let base = cut(base, 255usize.saturating_sub(counter.len() + suffix.len()));
        let target = folder.join(format!("{base}{counter}{suffix}"));
        match move_item(staged, &target) {
            Ok(()) => return Ok(target),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
    }
    unreachable!("there cannot be more available names than numbers")
}

fn cut(text: &str, limit: usize) -> &str {
    if text.len() <= limit {
        return text;
    }
    let end = text
        .grapheme_indices(true)
        .map(|(start, _)| start)
        .take_while(|&start| start <= limit)
        .last()
        .unwrap_or_default();
    &text[..end]
}
