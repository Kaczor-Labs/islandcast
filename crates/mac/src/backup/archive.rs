use std::collections::HashSet;
use std::ffi::{c_char, c_int, c_void};
use std::fs::{self, File, FileTimes, OpenOptions};
use std::io::{self, Write as _};
use std::os::fd::AsRawFd as _;
use std::os::unix::fs::OpenOptionsExt as _;
use std::path::Path;
use std::process::{Command, Stdio};
use std::ptr;
use std::time::{Duration, SystemTime};

const MANIFEST: &str = "manifest.json";
const CHUNK: usize = 64 * 1024;

/// Seal the staged files using the same `AppleArchive` fields and LZFSE compression as the source.
/// A write failure leaves any file at the chosen destination intact.
///
/// # Errors
/// Returns an error if compression, writing or replacing the destination fails.
pub fn seal(bundle: &Path, destination: &Path) -> io::Result<()> {
    let parent = destination
        .parent()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "Missing save directory"))?;
    let temporary = tempfile::NamedTempFile::new_in(parent)?;
    let status = Command::new("/usr/bin/aa")
        .args(["archive", "-a", "lzfse", "-exclude-field", "all"])
        .args(["-include-field", "typ,pat,dat,mod,mtm", "-d"])
        .arg(bundle)
        .stdout(Stdio::from(temporary.reopen()?))
        .stderr(Stdio::null())
        .status()?;
    if !status.success() {
        return Err(io::Error::other("AppleArchive couldn't write the file"));
    }
    temporary.as_file().sync_all()?;
    temporary.persist(destination)?;
    Ok(())
}

/// Read a file into a fresh private directory. Only approved regular file and directory paths
/// are created, and no archived ownership, permissions, or links are applied.
///
/// # Errors
/// Returns an error if the archive cannot be decoded, contains a rejected entry, or cannot be staged.
pub fn open(source: &Path, bundle: &Path, allows: impl Fn(&Path, bool) -> bool) -> io::Result<()> {
    let source = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(source)?;
    if !source.metadata()?.is_file() {
        return Err(damaged());
    }
    let stream = Decoder::new(&source)?;
    let mut header = Header(ptr::null_mut());
    let mut seen = HashSet::new();
    let mut buffer = vec![0; CHUNK];
    while stream.read_header(&mut header)? {
        let kind = header.kind()?;
        let path = header.path()?;
        // The archive writer includes the bundle directory itself with an empty path.
        if path.is_empty() && kind == b'D' && seen.insert(String::new()) {
            continue;
        }
        // A regular file and its parents must live entirely inside this staging tree.
        if path.split('/').any(|part| matches!(part, "" | "." | "..")) {
            return Err(damaged());
        }
        let relative = Path::new(&path);
        let directory = kind == b'D';
        if !allows(relative, directory) || !seen.insert(path.clone()) {
            return Err(damaged());
        }
        let destination = bundle.join(relative);
        if directory {
            fs::create_dir_all(destination)?;
        } else {
            let size = header.size()?;
            if path == MANIFEST && size > CHUNK as u64 {
                return Err(damaged());
            }
            if let Some(parent) = destination.parent() {
                fs::create_dir_all(parent)?;
            }
            let mut output = OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(destination)?;
            stream.copy_blob(size, &mut buffer, &mut output)?;
            if let Some(modified) = header.modified()? {
                output.set_times(FileTimes::new().set_modified(modified))?;
            }
        }
    }
    stream.finish()
}

fn damaged() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "Invalid AppleArchive entry")
}

// AppleArchive's AAFieldKey union has a four-byte ASCII field and native u32 field.
#[repr(C)]
union Key {
    bytes: [u8; 4],
    integer: u32,
}

const TYP: Key = Key { bytes: *b"TYP\0" };
const PAT: Key = Key { bytes: *b"PAT\0" };
const DAT: Key = Key { bytes: *b"DAT\0" };
const MTM: Key = Key { bytes: *b"MTM\0" };

type Handle = *mut c_void;
type EntryCallback =
    Option<unsafe extern "C" fn(*mut c_void, u32, *const c_char, *mut c_void) -> c_int>;

#[link(name = "AppleArchive")]
unsafe extern "C" {
    fn AAFileStreamOpenWithFD(fd: c_int, automatic_close: c_int) -> Handle;
    fn AADecompressionInputStreamOpen(stream: Handle, flags: u64, threads: c_int) -> Handle;
    fn AADecodeArchiveInputStreamOpen(
        stream: Handle,
        data: *mut c_void,
        callback: EntryCallback,
        flags: u64,
        threads: c_int,
    ) -> Handle;
    fn AAArchiveStreamReadHeader(stream: Handle, header: *mut Handle) -> c_int;
    fn AAArchiveStreamReadBlob(stream: Handle, key: Key, buffer: *mut u8, size: usize) -> c_int;
    fn AAArchiveStreamClose(stream: Handle) -> c_int;
    fn AAByteStreamClose(stream: Handle) -> c_int;
    fn AAHeaderDestroy(header: Handle);
    fn AAHeaderGetKeyIndex(header: Handle, key: Key) -> c_int;
    fn AAHeaderGetFieldUInt(header: Handle, index: u32, value: *mut u64) -> c_int;
    fn AAHeaderGetFieldString(
        header: Handle,
        index: u32,
        capacity: usize,
        value: *mut u8,
        length: *mut usize,
    ) -> c_int;
    fn AAHeaderGetFieldTimespec(header: Handle, index: u32, value: *mut libc::timespec) -> c_int;
    fn AAHeaderGetFieldBlob(header: Handle, index: u32, size: *mut u64, offset: *mut u64) -> c_int;
}

struct Decoder<'a> {
    _file: &'a File,
    file_stream: Handle,
    decompressor: Handle,
    archive: Handle,
}

impl<'a> Decoder<'a> {
    fn new(file: &'a File) -> io::Result<Self> {
        // SAFETY: The file stays open through the Decoder borrow, and AppleArchive owns each
        // returned stream until Decoder closes it, in reverse order.
        unsafe {
            let mut decoder = Self {
                _file: file,
                file_stream: AAFileStreamOpenWithFD(file.as_raw_fd(), 0),
                decompressor: ptr::null_mut(),
                archive: ptr::null_mut(),
            };
            if decoder.file_stream.is_null() {
                return Err(damaged());
            }
            decoder.decompressor = AADecompressionInputStreamOpen(decoder.file_stream, 0, 0);
            if decoder.decompressor.is_null() {
                return Err(damaged());
            }
            decoder.archive =
                AADecodeArchiveInputStreamOpen(decoder.decompressor, ptr::null_mut(), None, 0, 0);
            if decoder.archive.is_null() {
                return Err(damaged());
            }
            Ok(decoder)
        }
    }

    fn read_header(&self, header: &mut Header) -> io::Result<bool> {
        // SAFETY: archive is live. AppleArchive fills the owned header slot on success.
        match unsafe { AAArchiveStreamReadHeader(self.archive, &raw mut header.0) } {
            1 => Ok(true),
            0 => Ok(false),
            _ => Err(damaged()),
        }
    }

    fn copy_blob(
        &self,
        mut remaining: u64,
        buffer: &mut [u8],
        output: &mut File,
    ) -> io::Result<()> {
        while remaining != 0 {
            let length = buffer
                .len()
                .min(usize::try_from(remaining).unwrap_or(usize::MAX));
            // SAFETY: The live decoder reads at most length bytes into the buffer.
            if unsafe { AAArchiveStreamReadBlob(self.archive, DAT, buffer.as_mut_ptr(), length) }
                != 0
            {
                return Err(damaged());
            }
            output.write_all(&buffer[..length])?;
            remaining -= length as u64;
        }
        Ok(())
    }

    fn finish(mut self) -> io::Result<()> {
        self.close()
    }

    fn close(&mut self) -> io::Result<()> {
        // SAFETY: Each handle is owned, is closed at most once, and may be NULL. Inner streams
        // must close before their backing stream.
        let results = unsafe {
            [
                AAArchiveStreamClose(std::mem::replace(&mut self.archive, ptr::null_mut())),
                AAByteStreamClose(std::mem::replace(&mut self.decompressor, ptr::null_mut())),
                AAByteStreamClose(std::mem::replace(&mut self.file_stream, ptr::null_mut())),
            ]
        };
        if results.iter().any(|&result| result != 0) {
            return Err(damaged());
        }
        Ok(())
    }
}

impl Drop for Decoder<'_> {
    fn drop(&mut self) {
        let _ = self.close();
    }
}

struct Header(Handle);

impl Header {
    fn index(&self, key: Key) -> io::Result<u32> {
        // SAFETY: The read loop invokes this only after reading an owned header.
        u32::try_from(unsafe { AAHeaderGetKeyIndex(self.0, key) }).map_err(|_| damaged())
    }

    fn kind(&self) -> io::Result<u8> {
        let mut kind = 0;
        // SAFETY: TYP belongs to this live header and kind is valid output storage.
        let status = unsafe { AAHeaderGetFieldUInt(self.0, self.index(TYP)?, &raw mut kind) };
        match (status, u8::try_from(kind)) {
            (0, Ok(kind @ (b'D' | b'F'))) => Ok(kind),
            _ => Err(damaged()),
        }
    }

    fn path(&self) -> io::Result<String> {
        let mut bytes = [0; 4096];
        let mut length = 0;
        // SAFETY: Both output pointers are writable and capacity is the size of bytes.
        let status = unsafe {
            AAHeaderGetFieldString(
                self.0,
                self.index(PAT)?,
                bytes.len(),
                bytes.as_mut_ptr(),
                &raw mut length,
            )
        };
        if status != 0 || length >= bytes.len() || bytes[..length].contains(&0) {
            return Err(damaged());
        }
        String::from_utf8(bytes[..length].to_vec()).map_err(|_| damaged())
    }

    fn modified(&self) -> io::Result<Option<SystemTime>> {
        let Ok(index) = self.index(MTM) else {
            return Ok(None);
        };
        let mut time = libc::timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        // SAFETY: MTM belongs to this live header and time is valid output storage.
        if unsafe { AAHeaderGetFieldTimespec(self.0, index, &raw mut time) } != 0
            || !(0..1_000_000_000).contains(&time.tv_nsec)
        {
            return Err(damaged());
        }
        let epoch = SystemTime::UNIX_EPOCH;
        let seconds = Duration::from_secs(time.tv_sec.unsigned_abs());
        let base = if time.tv_sec.is_negative() {
            epoch.checked_sub(seconds)
        } else {
            epoch.checked_add(seconds)
        };
        base.and_then(|time_base| {
            time_base.checked_add(Duration::from_nanos(time.tv_nsec.unsigned_abs()))
        })
        .map(Some)
        .ok_or_else(damaged)
    }

    fn size(&self) -> io::Result<u64> {
        let mut size = 0;
        let mut offset = 0;
        // SAFETY: DAT belongs to this live header and both outputs are writable.
        if unsafe { AAHeaderGetFieldBlob(self.0, self.index(DAT)?, &raw mut size, &raw mut offset) }
            != 0
        {
            return Err(damaged());
        }
        Ok(size)
    }
}

impl Drop for Header {
    fn drop(&mut self) {
        // SAFETY: A successful read transfers ownership. AppleArchive accepts NULL too.
        unsafe { AAHeaderDestroy(self.0) };
    }
}

#[cfg(test)]
mod tests;
