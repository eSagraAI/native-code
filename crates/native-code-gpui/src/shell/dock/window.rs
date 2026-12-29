//! The dock's own window: always the same size, on the right side of the
//! screen, and open to clicks only where something is drawn.
use super::shape::{MARGIN, PANEL_HEIGHT, Rect, SIDE};
use gpui::{Pixels, px};

/// What the window keeps of itself, in window pixels.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Region {
    /// What takes the pointer; all of it when `None`. The rest belongs to
    /// whatever is behind.
    pub(super) pointer: Option<Vec<[i32; 4]>>,
    /// What shows something, for a desktop that would paint the rest black.
    pub(super) drawn: Option<Vec<[i32; 4]>>,
}

pub(super) const WIDTH: f32 = MARGIN + SIDE;
pub(super) const HEIGHT: f32 = PANEL_HEIGHT + MARGIN * 2.;

/// How far down the free part of the screen a window at `top` is, `0..=1`.
pub(super) fn offset_at(top: i32, area_top: i32, travel: i32) -> f32 {
    if travel <= 0 {
        return 0.5;
    }
    ((top - area_top) as f32 / travel as f32).clamp(0., 1.)
}

/// The window's top in logical pixels, for the initial frame before the
/// system can place it from the work area. A window taller than the area is centred.
pub(super) fn vertical(
    area_top: Pixels,
    area_height: Pixels,
    window_height: Pixels,
    offset: f32,
) -> Pixels {
    let travel = area_height - window_height;
    if travel <= px(0.) {
        area_top + travel / 2.
    } else {
        area_top + px(travel.as_f32() * offset.clamp(0., 1.))
    }
}

/// The window's top for an offset; a window taller than the screen is centred.
pub(super) fn top_at(offset: f32, area_top: i32, travel: i32) -> i32 {
    if travel <= 0 {
        return area_top + travel / 2;
    }
    area_top + (travel as f32 * offset.clamp(0., 1.)).round() as i32
}

#[cfg(windows)]
mod native {
    use super::*;
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows::Win32::Foundation::{HWND, POINT};
    use windows::Win32::Graphics::Gdi::{
        CombineRgn, CreateRectRgn, DeleteObject, GetMonitorInfoW, HRGN, MONITOR_DEFAULTTOPRIMARY,
        MONITORINFO, MonitorFromPoint, RGN_OR, SetWindowRgn,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        GetCursorPos, SWP_NOACTIVATE, SWP_NOOWNERZORDER, SWP_NOZORDER, SetWindowPos,
    };

    /// The window's handle, to act on it once the app is not borrowed: each of
    /// these calls sends the window messages while it runs.
    pub(crate) fn handle(window: &gpui::Window) -> Option<isize> {
        let handle = HasWindowHandle::window_handle(window).ok()?;
        let RawWindowHandle::Win32(raw) = handle.as_raw() else {
            return None;
        };
        Some(raw.hwnd.get())
    }

    fn hwnd(raw: isize) -> HWND {
        HWND(raw as *mut core::ffi::c_void)
    }

    pub(crate) fn pointer_y() -> Option<i32> {
        let mut at = POINT::default();
        unsafe { GetCursorPos(&mut at) }.ok().map(|()| at.y)
    }

    /// The primary screen's free area: left, top, right and bottom pixels.
    pub(crate) fn work_area() -> Option<[i32; 4]> {
        unsafe {
            let monitor = MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY);
            let mut info = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            GetMonitorInfoW(monitor, &mut info).as_bool().then_some([
                info.rcWork.left,
                info.rcWork.top,
                info.rcWork.right,
                info.rcWork.bottom,
            ])
        }
    }

    pub(crate) fn place(raw: isize, offset: f32, scale: f32) {
        let Some([_, top, right, bottom]) = work_area() else {
            return;
        };
        let (width, height) = (
            (WIDTH * scale).round() as i32,
            (HEIGHT * scale).round() as i32,
        );
        let top = top_at(offset, top, bottom - top - height);
        if let Err(error) = unsafe {
            SetWindowPos(
                hwnd(raw),
                None,
                right - width,
                top,
                width,
                height,
                SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOOWNERZORDER,
            )
        } {
            log::warn!("could not place the dock: {error}");
        }
    }

    pub(crate) fn set_region(raw: isize, region: Region) {
        unsafe {
            let region: Option<HRGN> = region.pointer.map(|parts| {
                let whole = CreateRectRgn(0, 0, 0, 0);
                for [left, top, right, bottom] in parts {
                    let part = CreateRectRgn(left, top, right, bottom);
                    CombineRgn(Some(whole), Some(whole), Some(part), RGN_OR);
                    let _ = DeleteObject(part.into());
                }
                whole
            });
            SetWindowRgn(hwnd(raw), region, true);
        }
    }
}

#[cfg(target_os = "linux")]
mod native {
    use super::*;
    use crate::platform::x11;
    pub(crate) use x11::{pointer_y, work_area};

    pub(crate) fn handle(window: &gpui::Window) -> Option<isize> {
        x11::id(window).map(|id| id as isize)
    }

    pub(crate) fn place(raw: isize, offset: f32, scale: f32) {
        let Some([_, top, right, bottom]) = work_area() else {
            return;
        };
        let (width, height) = (
            (WIDTH * scale).round() as i32,
            (HEIGHT * scale).round() as i32,
        );
        let top = top_at(offset, top, bottom - top - height);
        x11::place(raw as u32, right - width, top, width as u32, height as u32);
    }

    pub(crate) fn set_region(raw: isize, region: Region) {
        x11::set_region(
            raw as u32,
            region.pointer.as_deref(),
            region.drawn.as_deref(),
        );
    }
}

#[cfg(target_os = "macos")]
mod native {
    use super::*;
    use crate::platform::macos;
    pub(crate) use macos::{id as handle, pointer_y, work_area};

    pub(crate) fn place(raw: isize, offset: f32, scale: f32) {
        let Some([_, top, right, bottom]) = work_area() else {
            return;
        };
        let (width, height) = (
            (WIDTH * scale).round() as i32,
            (HEIGHT * scale).round() as i32,
        );
        let top = top_at(offset, top, bottom - top - height);
        macos::place(raw, right - width, top);
    }

    pub(crate) fn set_region(raw: isize, region: Region) {
        macos::set_region(raw, region.pointer);
    }
}

pub(super) use native::{handle, place, pointer_y, set_region, work_area};

/// Stage rectangles as window pixels.
pub(super) fn pixels(parts: &[Rect], scale: f32) -> Vec<[i32; 4]> {
    parts
        .iter()
        .map(|part| {
            [
                ((part.x + MARGIN).max(0.) * scale).floor() as i32,
                ((part.y + MARGIN).max(0.) * scale).floor() as i32,
                ((part.x + part.w + MARGIN).min(WIDTH) * scale).ceil() as i32,
                ((part.y + part.h + MARGIN).min(HEIGHT) * scale).ceil() as i32,
            ]
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_offset_survives_a_round_trip() {
        for offset in [0., 0.25, 0.5, 1.] {
            let top = top_at(offset, 40, 400);
            assert!((offset_at(top, 40, 400) - offset).abs() < 0.01);
        }
        assert_eq!(top_at(2., 0, 100), 100);
        assert_eq!(offset_at(-50, 0, 100), 0.);
    }

    #[test]
    fn a_short_screen_centres_the_dock() {
        assert_eq!(top_at(0., 0, -80), -40);
        assert_eq!(top_at(1., 0, -80), -40);
        assert_eq!(offset_at(-40, 0, -80), 0.5);
    }

    #[test]
    fn the_initial_frame_uses_the_saved_offset_and_stays_on_screen() {
        assert_eq!(vertical(px(40.), px(900.), px(640.), 0.25), px(105.));
        assert_eq!(vertical(px(40.), px(900.), px(640.), 2.), px(300.));
        assert_eq!(vertical(px(0.), px(560.), px(640.), 0.5), px(-40.));
    }

    #[test]
    fn regions_are_window_pixels_inside_the_window() {
        let part = Rect {
            x: SIDE - 10.,
            y: 0.,
            w: 50.,
            h: 20.,
        };
        let [left, top, right, bottom] = pixels(&[part], 1.5)[0];
        assert_eq!(left, ((WIDTH - 10.) * 1.5) as i32);
        assert_eq!((top, bottom), (60, 90));
        assert_eq!(right, (WIDTH * 1.5).ceil() as i32);
    }
}
