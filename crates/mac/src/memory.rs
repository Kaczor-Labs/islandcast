//! Gives memory the app has freed back to the system.

use std::ffi::c_void;
use std::ptr::null_mut;

unsafe extern "C" {
    /// libmalloc: returns free pages of `zone`, or of every zone when null, until `goal`
    /// bytes are released; 0 releases all it can.
    fn malloc_zone_pressure_relief(zone: *mut c_void, goal: usize) -> usize;
}

/// Hands the pages malloc keeps for reuse back to the system, so the footprint drops after a
/// surface closes instead of at the next memory pressure. Returns the bytes released.
pub fn release_memory() -> usize {
    // SAFETY: a null zone asks libmalloc to relieve every zone; no pointer is dereferenced.
    unsafe { malloc_zone_pressure_relief(null_mut(), 0) }
}
