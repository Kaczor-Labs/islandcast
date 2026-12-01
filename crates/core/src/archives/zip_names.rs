// Ported from Tinycast, Archives/Model/ZIPNameEncoding.swift,
// fa0347111a49e004c6fe2ea2f0491eb41c5d1b1b, AGPL-3.0-or-later.

use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;

pub(super) fn has_legacy_names(path: &Path) -> bool {
    read_names(path).unwrap_or(false)
}

fn read_names(path: &Path) -> io::Result<bool> {
    let mut file = File::open(path)?;
    let tail_size = file.metadata()?.len().min(22 + 65_535);
    file.seek(SeekFrom::End(-(tail_size as i64)))?;
    let mut tail = vec![0; tail_size as usize];
    file.read_exact(&mut tail)?;
    let Some(index) = tail
        .windows(22)
        .rposition(|record| record.starts_with(b"PK\x05\x06"))
    else {
        return Ok(false);
    };
    let size = u32::from_le_bytes([
        tail[index + 12],
        tail[index + 13],
        tail[index + 14],
        tail[index + 15],
    ]);
    let offset = u32::from_le_bytes([
        tail[index + 16],
        tail[index + 17],
        tail[index + 18],
        tail[index + 19],
    ]);
    if size > 64 << 20 || offset == u32::MAX {
        return Ok(false);
    }
    file.seek(SeekFrom::Start(u64::from(offset)))?;
    let mut directory = file.take(u64::from(size));
    let mut header = [0; 46];
    while directory.read_exact(&mut header).is_ok() && header.starts_with(b"PK\x01\x02") {
        let field = |offset| u16::from_le_bytes([header[offset], header[offset + 1]]);
        let mut name = vec![0; usize::from(field(28))];
        directory.read_exact(&mut name)?;
        if field(8) & 0x0800 == 0 && str::from_utf8(&name).is_err() {
            return Ok(true);
        }
        io::copy(
            &mut directory
                .by_ref()
                .take(u64::from(field(30)) + u64::from(field(32))),
            &mut io::sink(),
        )?;
    }
    Ok(false)
}
