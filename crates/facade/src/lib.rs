//! Versioned C entry points for the native host.

#[cfg(panic = "abort")]
compile_error!("the C facade requires panic unwinding");

mod capture;
mod decision;
mod native;
mod protocol;
mod shell;
mod speech;
mod worker;

#[cfg(test)]
mod tests;
#[cfg(test)]
mod worker_tests;

use std::ffi::OsStr;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::{mem, ptr, slice};

use protocol::Palette;

type Status = i32;

const OK: Status = 0;
const PANIC: Status = -1;
const POISONED: Status = -2;
const INVALID_ARGUMENT: Status = -3;
const FRAME_TOO_LARGE: Status = -4;
const INVALID_UTF8: Status = -5;
const INVALID_ENVELOPE: Status = -6;
const UNSUPPORTED_VERSION: Status = -7;
const QUEUE_FULL: Status = -8;
const INTERNAL: Status = -9;
const ABI_VERSION: u32 = 11;
const MAX_FRAME_BYTES: u32 = 64 * 1024;

#[derive(Default)]
struct IcCore {
    data: Option<PathBuf>,
    palette: Palette,
    native: native::Native,
    poisoned: bool,
    #[cfg(test)]
    panic_next: bool,
}

#[derive(Default)]
#[repr(C)]
struct IcBuf {
    data: *mut u8,
    len: u32,
}

impl IcBuf {
    fn from_bytes(bytes: Vec<u8>) -> Result<Self, Status> {
        Self::from_bytes_bounded(bytes, MAX_FRAME_BYTES as usize)
    }

    fn from_bytes_bounded(bytes: Vec<u8>, limit: usize) -> Result<Self, Status> {
        if bytes.is_empty() {
            return Ok(Self::default());
        }
        if bytes.len() > limit {
            return Err(INTERNAL);
        }
        let len = u32::try_from(bytes.len()).map_err(|_| INTERNAL)?;
        Ok(Self {
            data: Box::into_raw(bytes.into_boxed_slice()).cast(),
            len,
        })
    }
}

fn boundary(action: impl FnOnce() -> Result<(), Status>) -> Status {
    match catch_unwind(AssertUnwindSafe(action)) {
        Ok(Ok(())) => OK,
        Ok(Err(status)) => status,
        Err(payload) => {
            // A panic payload can have an arbitrary destructor.
            if let Err(payload) = catch_unwind(AssertUnwindSafe(|| drop(payload))) {
                mem::forget(payload);
            }
            PANIC
        }
    }
}

/// # Safety
/// A non-null handle must remain live and exclusively borrowed for this call.
unsafe fn with_core(
    core: *mut IcCore,
    action: impl FnOnce(&mut IcCore) -> Result<(), Status>,
) -> Status {
    // SAFETY: The caller guarantees a live, exclusively borrowed handle when non-null.
    let Some(core) = (unsafe { core.as_mut() }) else {
        return INVALID_ARGUMENT;
    };
    if core.poisoned {
        return POISONED;
    }
    let status = boundary(|| action(core));
    if status == PANIC {
        core.poisoned = true;
    }
    status
}

/// # Safety
/// For a non-empty frame within the size limit, the input must be readable for `len`
/// bytes and stay unchanged until the frame is released. The returned borrow may
/// not outlive the caller's input.
unsafe fn frame<'call>(data: *const u8, len: u32) -> Result<&'call [u8], Status> {
    // SAFETY: The caller guarantees a readable input within the frame limit.
    unsafe { frame_with_limit(data, len, MAX_FRAME_BYTES) }
}

/// # Safety
/// The same as `frame`, with the given byte limit.
unsafe fn frame_with_limit<'call>(
    data: *const u8,
    len: u32,
    limit: u32,
) -> Result<&'call [u8], Status> {
    if len > limit {
        return Err(FRAME_TOO_LARGE);
    }
    if len == 0 {
        return Ok(&[]);
    }
    if data.is_null() {
        return Err(INVALID_ARGUMENT);
    }
    // SAFETY: The input meets the caller contract and the cap fits in isize.
    Ok(unsafe { slice::from_raw_parts(data, len as usize) })
}

#[cfg(unix)]
fn path_from_bytes(bytes: &[u8]) -> Result<&Path, Status> {
    use std::os::unix::ffi::OsStrExt;

    let path = Path::new(OsStr::from_bytes(bytes));
    if !path.is_absolute() || bytes.contains(&0) {
        return Err(INVALID_ARGUMENT);
    }
    Ok(path)
}

#[cfg(not(unix))]
compile_error!("the C facade requires Unix filesystem bytes");

/// # Safety
/// When non-null, `out` must be writable and aligned.
#[unsafe(no_mangle)]
unsafe extern "C" fn ic_abi_version(out: *mut u32) -> Status {
    boundary(|| {
        if out.is_null() {
            return Err(INVALID_ARGUMENT);
        }
        // SAFETY: Non-null output storage is writable and aligned.
        unsafe { out.write(ABI_VERSION) };
        Ok(())
    })
}

/// # Safety
/// The inputs must satisfy `frame` and `out` must be writable, aligned and
/// disjoint from the input when non-null.
#[unsafe(no_mangle)]
unsafe extern "C" fn ic_core_open(data: *const u8, len: u32, out: *mut *mut IcCore) -> Status {
    boundary(|| {
        if out.is_null() {
            return Err(INVALID_ARGUMENT);
        }
        // SAFETY: Non-null output storage is writable, aligned and disjoint.
        unsafe { out.write(ptr::null_mut()) };
        // SAFETY: The caller guarantees readable, call-scoped input.
        let input = unsafe { frame(data, len) }?;
        let data = if input.is_empty() {
            None
        } else {
            Some(path_from_bytes(input)?.to_owned())
        };
        let core = Box::new(IcCore {
            data,
            ..IcCore::default()
        });
        // SAFETY: Non-null output storage is writable, aligned and disjoint.
        unsafe { out.write(Box::into_raw(core)) };
        Ok(())
    })
}

/// # Safety
/// A non-null handle must be live, exclusively owned and consumed exactly once.
#[unsafe(no_mangle)]
unsafe extern "C" fn ic_core_close(core: *mut IcCore) -> Status {
    boundary(|| {
        if core.is_null() {
            return Err(INVALID_ARGUMENT);
        }
        // SAFETY: The caller guarantees exclusive access to a live handle.
        if unsafe { &*core }.native.needs_main_thread() {
            return Err(INVALID_ARGUMENT);
        }
        // SAFETY: ic_core_open allocated this box and the caller relinquishes it here.
        drop(unsafe { Box::from_raw(core) });
        Ok(())
    })
}

/// # Safety
/// The handle and input must satisfy `with_core` and `frame`. Non-null output
/// storage must be writable and disjoint from both.
#[unsafe(no_mangle)]
unsafe extern "C" fn ic_call(
    core: *mut IcCore,
    data: *const u8,
    len: u32,
    wake: *mut u8,
) -> Status {
    if !wake.is_null() {
        // SAFETY: Non-null output storage is writable and disjoint.
        unsafe { wake.write(0) };
    }
    // SAFETY: The handle is exclusively borrowed and all pointers meet their contracts.
    unsafe {
        with_core(core, |core| {
            if wake.is_null() {
                return Err(INVALID_ARGUMENT);
            }
            #[cfg(test)]
            if mem::take(&mut core.panic_next) {
                panic!("test panic during ic_call");
            }
            let request = protocol::decode(frame(data, len)?)?;
            wake.write(u8::from(core.palette.call(request, core.data.as_deref())?));
            Ok(())
        })
    }
}

/// # Safety
/// The handle must satisfy `with_core`. Non-null output storage must be writable,
/// aligned, disjoint from the handle, and hold no outstanding allocation.
#[unsafe(no_mangle)]
unsafe extern "C" fn ic_drain(core: *mut IcCore, out: *mut IcBuf) -> Status {
    if !out.is_null() {
        // SAFETY: Non-null output storage is writable, aligned and disjoint.
        unsafe { out.write(IcBuf::default()) };
    }
    // SAFETY: The handle is exclusively borrowed and output storage meets its contract.
    unsafe {
        with_core(core, |core| {
            if out.is_null() {
                return Err(INVALID_ARGUMENT);
            }
            out.write(core.palette.drain()?);
            Ok(())
        })
    }
}

/// # Safety
/// A non-empty buffer must come from this library. Pass it here exactly once with both fields unchanged.
#[unsafe(no_mangle)]
unsafe extern "C" fn ic_buf_free(buf: IcBuf) -> Status {
    boundary(|| {
        match (buf.data.is_null(), buf.len) {
            (true, 0) => Ok(()),
            (true, _) | (false, 0) => Err(INVALID_ARGUMENT),
            (false, len) => {
                let allocation = ptr::slice_from_raw_parts_mut(buf.data, len as usize);
                // SAFETY: This exactly reconstructs the boxed slice that was handed out.
                drop(unsafe { Box::from_raw(allocation) });
                Ok(())
            }
        }
    })
}
