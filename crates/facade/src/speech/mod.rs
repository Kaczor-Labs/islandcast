pub(crate) mod infer;

#[cfg(any(target_os = "macos", test))]
mod host;
#[cfg(any(target_os = "macos", test))]
mod process;

#[cfg(test)]
mod tests;

#[cfg(target_os = "macos")]
mod dictation;
#[cfg(target_os = "macos")]
mod native;
