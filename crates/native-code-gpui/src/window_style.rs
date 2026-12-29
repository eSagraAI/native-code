//! Window-manager tweaks for the app's own frameless popups.

/// Turns off the DWM border, rounded corners and non-client rendering for a
/// frameless popup so only the app's painted card is visible on Windows.
/// Returns false on other platforms or when the handle is unavailable.
#[cfg(windows)]
pub(crate) fn borderless_popup(window: &gpui::Window) -> bool {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows::Win32::Foundation::HWND;
    use windows::Win32::Graphics::Dwm::{
        DWMNCRP_DISABLED, DWMWA_BORDER_COLOR, DWMWA_COLOR_NONE, DWMWA_NCRENDERING_POLICY,
        DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND, DwmSetWindowAttribute,
    };

    let Ok(handle) = HasWindowHandle::window_handle(window) else {
        return false;
    };
    let RawWindowHandle::Win32(raw) = handle.as_raw() else {
        return false;
    };
    let hwnd = HWND(raw.hwnd.get() as *mut core::ffi::c_void);
    let border = DWMWA_COLOR_NONE;
    let corner = DWMWCP_DONOTROUND;
    let non_client = DWMNCRP_DISABLED;
    unsafe {
        let border = DwmSetWindowAttribute(
            hwnd,
            DWMWA_BORDER_COLOR,
            &border as *const _ as *const _,
            std::mem::size_of_val(&border) as u32,
        );
        let corner = DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            &corner as *const _ as *const _,
            std::mem::size_of_val(&corner) as u32,
        );
        let non_client = DwmSetWindowAttribute(
            hwnd,
            DWMWA_NCRENDERING_POLICY,
            &non_client as *const _ as *const _,
            std::mem::size_of_val(&non_client) as u32,
        );
        border.is_ok() || corner.is_ok() || non_client.is_ok()
    }
}

/// A frameless popup that never becomes foreground just because the pointer
/// clicked it. The dock uses this: hovering, resizing, clicking a thread row
/// or collapsing it must leave keyboard focus where it was, while its composer
/// calls `activate_window` explicitly when the user goes to type.
#[cfg(windows)]
pub(crate) fn non_activating_popup(window: &gpui::Window) -> bool {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{
        GWL_EXSTYLE, GetWindowLongPtrW, SetWindowLongPtrW, WS_EX_NOACTIVATE,
    };

    let bordered = borderless_popup(window);
    let Ok(handle) = HasWindowHandle::window_handle(window) else {
        return bordered;
    };
    let RawWindowHandle::Win32(raw) = handle.as_raw() else {
        return bordered;
    };
    let hwnd = HWND(raw.hwnd.get() as *mut core::ffi::c_void);
    unsafe {
        let style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        let no_activate = WS_EX_NOACTIVATE.0 as isize;
        if style & no_activate == 0 {
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, style | no_activate);
        }
    }
    bordered
}

/// Takes the window manager's frame off a chat in its own window.
#[cfg(target_os = "linux")]
pub(crate) fn borderless_popup(window: &gpui::Window) -> bool {
    use crate::platform::x11;
    x11::id(window).map(x11::float).is_some()
}

#[cfg(not(any(windows, target_os = "linux")))]
pub(crate) fn borderless_popup(_window: &gpui::Window) -> bool {
    false
}

#[cfg(not(windows))]
pub(crate) fn non_activating_popup(_window: &gpui::Window) -> bool {
    false
}
