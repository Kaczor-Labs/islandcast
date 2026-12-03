use std::str;

use core_rules::{Display, Rect, ipc, island};

use crate::{
    INTERNAL, INVALID_ARGUMENT, INVALID_ENVELOPE, INVALID_UTF8, IcBuf, Status, boundary, frame,
};

#[derive(Clone, Copy, Debug, Default, serde::Deserialize)]
#[repr(C)]
pub(super) struct IcRect {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
}

impl From<IcRect> for Rect {
    fn from(rect: IcRect) -> Self {
        Self {
            x: rect.x,
            y: rect.y,
            width: rect.width,
            height: rect.height,
        }
    }
}

impl From<Rect> for IcRect {
    fn from(rect: Rect) -> Self {
        let Rect {
            x,
            y,
            width,
            height,
        } = rect;
        Self {
            x,
            y,
            width,
            height,
        }
    }
}

#[derive(Clone, Copy, Debug, serde::Deserialize)]
#[repr(C)]
pub(super) struct IcDisplay {
    frame: IcRect,
    menu_bar_height: f64,
    built_in: u8,
}

impl TryFrom<IcDisplay> for Display {
    type Error = Status;

    fn try_from(display: IcDisplay) -> Result<Self, Status> {
        let IcRect {
            x,
            y,
            width,
            height,
        } = display.frame;
        let menu_bar_height = display.menu_bar_height;
        if ![x, y, width, height, menu_bar_height]
            .into_iter()
            .all(f64::is_finite)
            || width <= 0.0
            || height <= 0.0
            || display.built_in > 1
        {
            return Err(INVALID_ARGUMENT);
        }
        Ok(Self {
            frame: Rect {
                x,
                y,
                width,
                height,
            },
            menu_bar_height,
            built_in: display.built_in == 1,
        })
    }
}

/// # Safety
/// Non-null outputs must be writable and disjoint. A nonempty display array
/// must contain `count` initialized elements and share no storage with outputs.
#[unsafe(no_mangle)]
unsafe extern "C" fn ic_pill_frame(
    displays: *const IcDisplay,
    count: u32,
    out_frame: *mut IcRect,
    out_visible: *mut u8,
) -> Status {
    boundary(|| {
        if out_frame.is_null() || out_visible.is_null() {
            return Err(INVALID_ARGUMENT);
        }
        // SAFETY: Both outputs are writable and disjoint by contract.
        unsafe {
            out_frame.write(IcRect::default());
            out_visible.write(0);
        }
        let count = count as usize;
        if count == 0 {
            return Ok(());
        }
        if displays.is_null() || count > isize::MAX as usize / size_of::<IcDisplay>() {
            return Err(INVALID_ARGUMENT);
        }
        // SAFETY: The pointer, array length, and lifetime meet the caller's contract.
        let displays = unsafe { std::slice::from_raw_parts(displays, count) };
        let displays: Vec<Display> = displays
            .iter()
            .copied()
            .map(Display::try_from)
            .collect::<Result<_, _>>()?;
        if let Some(rect) = island::pill_frame(&displays) {
            // SAFETY: Both outputs are writable and disjoint by contract.
            unsafe {
                out_frame.write(rect.into());
                out_visible.write(1);
            }
        }
        Ok(())
    })
}

fn push_frame(args: &[u8]) -> Result<String, (Status, String)> {
    let args = if args.is_empty() {
        Vec::new()
    } else {
        let args = args
            .strip_suffix(&[0])
            .ok_or((INVALID_ENVELOPE, "arguments must end with NUL".to_owned()))?;
        let args = str::from_utf8(args).map_err(|_| {
            (
                INVALID_UTF8,
                format!("arguments must be UTF-8\n{}", ipc::USAGE),
            )
        })?;
        args.split('\0').map(str::to_owned).collect()
    };
    let event = ipc::parse_push(&args).map_err(|error| (INVALID_ENVELOPE, error.to_string()))?;
    ipc::encode(&event).map_err(|error| (INTERNAL, error.to_string()))
}

/// # Safety
/// Args obey `frame` and out must be writable, aligned and disjoint from args.
#[unsafe(no_mangle)]
unsafe extern "C" fn ic_push_frame(args: *const u8, len: u32, out: *mut IcBuf) -> Status {
    boundary(|| {
        if out.is_null() {
            return Err(INVALID_ARGUMENT);
        }
        // SAFETY: The output is writable by contract.
        unsafe { out.write(IcBuf::default()) };
        // SAFETY: The caller guarantees the input contract for the duration of this call.
        let args = unsafe { frame(args, len) }?;
        let (output, status) = match push_frame(args) {
            Ok(line) => (line, Ok(())),
            Err((status, error)) => (error, Err(status)),
        };
        let output = IcBuf::from_bytes(output.into_bytes())?;
        // SAFETY: The output is writable and disjoint from the input.
        unsafe { out.write(output) };
        status
    })
}

#[cfg(test)]
mod tests {
    use std::ptr;

    use super::*;
    use crate::{FRAME_TOO_LARGE, MAX_FRAME_BYTES, OK, ic_buf_free};

    #[test]
    fn shell_calls_use_core_geometry_and_push_v1() {
        let display = IcDisplay {
            frame: IcRect {
                x: -1200.0,
                y: 240.0,
                width: 1200.0,
                height: 800.0,
            },
            menu_bar_height: 30.0,
            built_in: 0,
        };
        let mut rect = IcRect::default();
        let mut visible = 0;
        let mut frame = IcBuf::default();
        let clear = b"--kind\0clear-all\0";
        let invalid = b"--kind\0\xff\0";
        // SAFETY: All inputs and outputs are local, live and disjoint.
        unsafe {
            assert_eq!(ic_pill_frame(&display, 1, &mut rect, &mut visible), OK);
            assert_eq!(
                (visible, rect.x, rect.y, rect.width, rect.height),
                (1, -648.0, 1010.0, 96.0, 24.0)
            );
            let built_in = IcDisplay {
                built_in: 1,
                ..display
            };
            assert_eq!(ic_pill_frame(&built_in, 1, &mut rect, &mut visible), OK);
            assert_eq!(visible, 0);
            for (args, expected) in [(clear.as_slice(), OK), (invalid.as_slice(), INVALID_UTF8)] {
                assert_eq!(
                    ic_push_frame(args.as_ptr(), args.len() as u32, &mut frame),
                    expected
                );
                assert!(!frame.data.is_null());
                let bytes = std::slice::from_raw_parts(frame.data, frame.len as usize);
                if expected == OK {
                    assert_eq!(bytes, b"{\"v\":1,\"event\":{\"kind\":\"clear_all\"}}\n");
                } else {
                    assert!(bytes.starts_with(b"arguments must be UTF-8\n"));
                }
                assert_eq!(ic_buf_free(frame), OK);
                frame = IcBuf::default();
            }
        }
    }

    #[test]
    fn pill_frame_rejects_bad_abi_inputs() {
        let display = IcDisplay {
            frame: IcRect {
                width: 1200.0,
                height: 800.0,
                ..IcRect::default()
            },
            menu_bar_height: 30.0,
            built_in: 0,
        };
        let mut rect = IcRect::default();
        let mut visible = 0;
        // SAFETY: All non-null pointers are live, aligned and disjoint.
        unsafe {
            assert_eq!(
                ic_pill_frame(ptr::null(), 1, &mut rect, &mut visible),
                INVALID_ARGUMENT
            );
            assert_eq!(
                ic_pill_frame(&display, 1, ptr::null_mut(), &mut visible),
                INVALID_ARGUMENT
            );
            assert_eq!(
                ic_pill_frame(&display, 1, &mut rect, ptr::null_mut()),
                INVALID_ARGUMENT
            );
            for invalid in [
                IcDisplay {
                    frame: IcRect {
                        x: f64::NAN,
                        ..display.frame
                    },
                    ..display
                },
                IcDisplay {
                    menu_bar_height: f64::INFINITY,
                    ..display
                },
                IcDisplay {
                    built_in: 2,
                    ..display
                },
                IcDisplay {
                    frame: IcRect {
                        width: 0.0,
                        ..display.frame
                    },
                    ..display
                },
                IcDisplay {
                    frame: IcRect {
                        height: -1.0,
                        ..display.frame
                    },
                    ..display
                },
            ] {
                rect = display.frame;
                visible = 1;
                assert_eq!(
                    ic_pill_frame(&invalid, 1, &mut rect, &mut visible),
                    INVALID_ARGUMENT,
                    "display {invalid:?}"
                );
                assert_eq!(
                    (visible, rect.x, rect.y, rect.width, rect.height),
                    (0, 0.0, 0.0, 0.0, 0.0)
                );
            }
        }
    }

    #[test]
    fn push_frame_rejects_bad_abi_inputs() {
        let oversized = vec![b'x'; MAX_FRAME_BYTES as usize + 1];
        let unterminated = b"--kind\0clear-all";
        let mut out = IcBuf::default();
        // SAFETY: All non-null inputs have the stated length and are disjoint from the output.
        unsafe {
            assert_eq!(ic_push_frame(ptr::null(), 1, &mut out), INVALID_ARGUMENT);
            assert!(out.data.is_null());
            assert_eq!(out.len, 0);
            assert_eq!(
                ic_push_frame(ptr::null(), 0, ptr::null_mut()),
                INVALID_ARGUMENT
            );
            assert_eq!(
                ic_push_frame(oversized.as_ptr(), oversized.len() as u32, &mut out),
                FRAME_TOO_LARGE
            );
            assert!(out.data.is_null());
            assert_eq!(out.len, 0);
            assert_eq!(
                ic_push_frame(unterminated.as_ptr(), unterminated.len() as u32, &mut out),
                INVALID_ENVELOPE
            );
            assert!(!out.data.is_null());
            let diagnostic = std::slice::from_raw_parts(out.data, out.len as usize);
            assert_eq!(diagnostic, b"arguments must end with NUL");
            assert_eq!(ic_buf_free(out), OK);
        }
    }
}
