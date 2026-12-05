pub mod focus;
pub mod region;
pub mod surface;

#[cfg(all(target_os = "linux", feature = "gtk"))]
#[deny(clippy::undocumented_unsafe_blocks)]
pub mod focus_grab;
#[cfg(all(target_os = "linux", feature = "gtk"))]
pub mod morph;
#[cfg(all(target_os = "linux", feature = "gtk"))]
pub mod window;
