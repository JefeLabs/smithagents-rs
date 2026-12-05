//! Own-window matching, the capture check and the fake. Pure: nothing here
//! lists windows or captures the screen.

use smithagents_capture::{
    checked, pick_window, test_pattern, CaptureError, Capturer, FakeCapturer, Frame, Screenshot,
    WindowInfo, WindowTarget, EMPTY_CAPTURE, WRONG_SIZE_CAPTURE,
};

fn target(pid: u32, width: f32, height: f32) -> WindowTarget {
    WindowTarget {
        pid,
        frame: Frame {
            x: 100.0,
            y: 50.0,
            width,
            height,
        },
        scale: 2.0,
        window_id: None,
    }
}

fn app_window() -> WindowTarget {
    target(42, 1200.0, 760.0)
}

fn window(pid: u32, width: u32, height: u32) -> WindowInfo {
    WindowInfo {
        pid,
        window_id: None,
        x: 100,
        y: 50,
        width,
        height,
        minimized: false,
    }
}

fn window_at(pid: u32, x: i32, y: i32, width: u32, height: u32) -> WindowInfo {
    WindowInfo {
        x,
        y,
        ..window(pid, width, height)
    }
}

/// A width x height picture of one color whose four corners are fully
/// transparent, as a real window capture's rounded corners are.
fn with_transparent_corners(mut shot: Screenshot) -> Screenshot {
    let (width, height) = (shot.width as usize, shot.height as usize);
    for (x, y) in [
        (0, 0),
        (width - 1, 0),
        (0, height - 1),
        (width - 1, height - 1),
    ] {
        let at = (y * width + x) * 4;
        shot.rgba[at..at + 4].copy_from_slice(&[0, 0, 0, 0]);
    }
    shot
}

fn gray(width: u32, height: u32) -> Screenshot {
    Screenshot {
        width,
        height,
        rgba: [128, 128, 128, 255].repeat((width * height) as usize),
    }
}

fn empty() -> Result<Screenshot, CaptureError> {
    Err(CaptureError::Failed(EMPTY_CAPTURE.into()))
}

#[test]
fn picks_the_window_of_this_process_with_the_matching_size() {
    let windows = [
        window(7, 1200, 760),
        window(42, 1200, 760),
        window(42, 300, 200),
    ];
    assert_eq!(pick_window(&windows, &app_window()), Some(1));
}

#[test]
fn the_closest_size_wins_and_the_first_on_a_tie() {
    let windows = [
        window(42, 1201, 761),
        window(42, 1200, 760),
        window(42, 1200, 760),
    ];
    assert_eq!(pick_window(&windows, &app_window()), Some(1));
}

#[test]
fn two_points_off_matches_and_three_does_not() {
    assert_eq!(
        pick_window(&[window(42, 1202, 758)], &app_window()),
        Some(0)
    );
    assert_eq!(pick_window(&[window(42, 1203, 760)], &app_window()), None);
}

#[test]
fn position_orders_windows_that_match_but_never_excludes_one() {
    // Two of our windows with the same size: the one at the target's place wins,
    // wherever it is listed.
    let windows = [
        window_at(42, 900, 400, 1200, 760),
        window_at(42, 100, 50, 1200, 760),
    ];
    assert_eq!(pick_window(&windows, &app_window()), Some(1));
    let windows = [
        window_at(42, 100, 50, 1200, 760),
        window_at(42, 900, 400, 1200, 760),
    ];
    assert_eq!(pick_window(&windows, &app_window()), Some(0));

    // On a second display GPUI's origin is not the system's: a window far from
    // the target's place still matches by process and size.
    let far = [window_at(42, 3000, -900, 1200, 760)];
    assert_eq!(pick_window(&far, &app_window()), Some(0));

    // The size still comes first: a closer size beats a closer place.
    let windows = [
        window_at(42, 100, 50, 1202, 760),
        window_at(42, 900, 400, 1200, 760),
    ];
    assert_eq!(pick_window(&windows, &app_window()), Some(1));

    // And another process's window at the very place never matches.
    assert_eq!(
        pick_window(&[window_at(7, 100, 50, 1200, 760)], &app_window()),
        None
    );
}

#[test]
fn a_minimized_window_never_matches() {
    let minimized = WindowInfo {
        minimized: true,
        ..window(42, 1200, 760)
    };
    assert_eq!(pick_window(&[minimized], &app_window()), None);
    assert_eq!(pick_window(&[], &app_window()), None);
}

#[test]
fn an_empty_or_single_color_capture_is_refused() {
    let nothing = |width, height| Screenshot {
        width,
        height,
        rgba: Vec::new(),
    };
    assert_eq!(checked(nothing(0, 0)), empty());
    assert_eq!(checked(nothing(4, 0)), empty());
    assert_eq!(checked(gray(4, 4)), empty());

    let mut one_pixel_changed = gray(4, 4);
    one_pixel_changed.rgba[4 * 9] = 127;
    assert_eq!(checked(one_pixel_changed.clone()), Ok(one_pixel_changed));
}

/// Anti-aliased rounded corners: pixels next to each corner that are only
/// partly opaque, each a color of its own.
fn with_soft_corners(mut shot: Screenshot) -> Screenshot {
    let (width, height) = (shot.width as usize, shot.height as usize);
    let soft = [[250, 10, 10, 1], [10, 250, 10, 128], [10, 10, 250, 254]];
    for (corner_x, corner_y, step_x, step_y) in [
        (0, 0, 1, 1),
        (width - 1, 0, -1, 1),
        (0, height - 1, 1, -1),
        (width - 1, height - 1, -1, -1),
    ] {
        let near = [(1, 0), (0, 1), (1, 1)];
        for ((dx, dy), color) in near.into_iter().zip(soft) {
            let x = (corner_x as isize + dx * step_x) as usize;
            let y = (corner_y as isize + dy * step_y) as usize;
            let at = (y * width + x) * 4;
            shot.rgba[at..at + 4].copy_from_slice(&color);
        }
    }
    shot
}

#[test]
fn only_fully_opaque_pixels_decide_whether_a_capture_is_empty() {
    // One color inside rounded corners: transparent, then partly opaque
    // edge pixels of other colors.
    let one_gray = with_soft_corners(with_transparent_corners(gray(8, 6)));
    assert_eq!(checked(one_gray), empty());

    // Nothing fully opaque at all, however varied.
    let mut partly = test_pattern(8, 6);
    for pixel in partly.rgba.chunks_mut(4) {
        pixel[3] = 128;
    }
    assert_eq!(checked(partly), empty(), "only partly opaque pixels");
    let clear = Screenshot {
        width: 4,
        height: 4,
        rgba: [10, 20, 30, 0].repeat(16),
    };
    assert_eq!(checked(clear), empty(), "nothing opaque at all");

    // A real picture with the same corners is usable.
    let varied = with_soft_corners(with_transparent_corners(test_pattern(8, 6)));
    assert_eq!(checked(varied.clone()), Ok(varied));
}

#[test]
fn a_buffer_of_the_wrong_length_is_refused() {
    let short = Screenshot {
        width: 4,
        height: 4,
        rgba: vec![0; 60],
    };
    assert_eq!(
        checked(short),
        Err(CaptureError::Failed(WRONG_SIZE_CAPTURE.into()))
    );
}

#[test]
fn the_fake_records_each_target_and_answers_what_it_was_given() {
    let fake = FakeCapturer::new(Ok(test_pattern(3, 2)));
    let first = app_window();
    let second = target(42, 800.0, 600.0);

    assert_eq!(fake.capture_window(&first), Ok(test_pattern(3, 2)));
    assert_eq!(fake.capture_window(&second), Ok(test_pattern(3, 2)));
    assert_eq!(fake.calls(), vec![first, second]);

    fake.set(Err(CaptureError::PermissionDenied));
    assert_eq!(
        fake.capture_window(&first),
        Err(CaptureError::PermissionDenied)
    );
    assert_eq!(fake.calls(), vec![first, second, first]);

    let pattern = checked(test_pattern(2400, 1512)).expect("a test pattern is never empty");
    assert_eq!((pattern.width, pattern.height), (2400, 1512));
    assert_eq!(pattern.rgba.len(), 2400 * 1512 * 4);

    assert_eq!(CaptureError::Failed("x".into()).to_string(), "x");
}

#[test]
fn the_test_pattern_has_no_two_equal_neighbours() {
    let (width, height) = (300, 260);
    let shot = test_pattern(width, height);
    let pixel = |x: u32, y: u32| {
        let at = ((y * width + x) * 4) as usize;
        &shot.rgba[at..at + 4]
    };
    for y in 0..height {
        for x in 0..width {
            if x + 1 < width {
                assert_ne!(pixel(x, y), pixel(x + 1, y), "at ({x}, {y}) and its right");
            }
            if y + 1 < height {
                assert_ne!(pixel(x, y), pixel(x, y + 1), "at ({x}, {y}) and below");
            }
        }
    }
}

#[test]
fn prefers_exact_window_id_over_identically_sized_windows_of_same_pid() {
    let first = WindowInfo {
        window_id: Some(101),
        ..window(42, 1200, 760)
    };
    let second = WindowInfo {
        window_id: Some(202),
        ..window(42, 1200, 760)
    };
    let target = WindowTarget {
        window_id: Some(202),
        ..app_window()
    };
    assert_eq!(
        pick_window(&[first.clone(), second.clone()], &target),
        Some(1)
    );

    // A non-matching window_id when the OS reports IDs returns None instead of
    // silently capturing the wrong window of the same size.
    let missing = WindowTarget {
        window_id: Some(999),
        ..app_window()
    };
    assert_eq!(pick_window(&[first, second], &missing), None);
}

#[test]
fn window_id_from_raw_extracts_xlib_xcb_win32_safely() {
    use raw_window_handle::{
        AppKitWindowHandle, RawWindowHandle, Win32WindowHandle, XcbWindowHandle, XlibWindowHandle,
    };
    use smithagents_capture::window_id_from_raw;
    use std::num::{NonZeroIsize, NonZeroU32};
    use std::ptr::NonNull;

    assert_eq!(
        window_id_from_raw(RawWindowHandle::Xlib(XlibWindowHandle::new(42))),
        Some(42)
    );
    assert_eq!(
        window_id_from_raw(RawWindowHandle::Xcb(XcbWindowHandle::new(
            NonZeroU32::new(7).unwrap()
        ))),
        Some(7)
    );
    assert_eq!(
        window_id_from_raw(RawWindowHandle::Win32(Win32WindowHandle::new(
            NonZeroIsize::new(9).unwrap()
        ))),
        Some(9)
    );
    assert_eq!(
        window_id_from_raw(RawWindowHandle::AppKit(AppKitWindowHandle::new(
            NonNull::dangling()
        ))),
        None
    );
}
