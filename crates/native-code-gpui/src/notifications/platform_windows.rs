//! Windows toast notifications through GPUI's WinRT toast bridge.
//!
//! GPUI registers the process AppUserModelID, builds a ToastGeneric XML
//! document and delivers it through `ToastNotificationManager`; Windows owns
//! Focus Assist / Do Not Disturb and the notification center. This module adds
//! the delivery policy (OS settings check, dedupe, rate limit) and routes
//! toast activations back to the shell as [`Target`] clicks.

#[cfg(test)]
use std::cell::Cell;
use std::{
    cell::RefCell,
    collections::VecDeque,
    path::{Path, PathBuf},
};

use super::{Notification, Permission, Target, resolved};
use crate::notifications::delivery::NotificationGate;

const APP_ID: &str = "NativeCode.NativeCode";
const APP_NAME: &str = "Native Code";

thread_local! {
    /// Toast activations arrive on the main thread; the shell drains them on
    /// its notification poll. A thread-local keeps test platforms isolated.
    static CLICKS: RefCell<VecDeque<Target>> = const { RefCell::new(VecDeque::new()) };
    static GATE: RefCell<NotificationGate> = RefCell::new(NotificationGate::default());
    #[cfg(test)]
    static OS_ENABLED_OVERRIDE: std::cell::Cell<Option<bool>> =
        const { std::cell::Cell::new(None) };
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

fn registry_dword(subkey: &str, value: &str) -> Option<u32> {
    use windows::Win32::Foundation::ERROR_SUCCESS;
    use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
    use windows::core::PCWSTR;

    let subkey = wide(subkey);
    let value = wide(value);
    let mut data = 0u32;
    let mut size = std::mem::size_of::<u32>() as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            PCWSTR(subkey.as_ptr()),
            PCWSTR(value.as_ptr()),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut data as *mut u32 as *mut core::ffi::c_void),
            Some(&mut size),
        )
    };
    (status == ERROR_SUCCESS).then_some(data)
}

/// Pure decision over the two Windows notification switches: the global
/// "Notifications" master switch and this app's own "Allowed" switch. Missing
/// values mean "not disabled by the user".
fn notifications_enabled_by_os(toast_enabled: Option<u32>, app_enabled: Option<u32>) -> bool {
    toast_enabled != Some(0) && app_enabled != Some(0)
}

fn os_notifications_enabled() -> bool {
    #[cfg(test)]
    if let Some(enabled) = OS_ENABLED_OVERRIDE.with(Cell::get) {
        return enabled;
    }
    notifications_enabled_by_os(
        registry_dword(
            r"Software\Microsoft\Windows\CurrentVersion\PushNotifications",
            "ToastEnabled",
        ),
        registry_dword(
            r"Software\Microsoft\Windows\CurrentVersion\Notifications\Settings\NativeCode.NativeCode",
            "Enabled",
        ),
    )
}

pub fn initialize(app: &gpui::App) -> bool {
    app.set_app_identity(APP_ID, APP_NAME);
    app.on_system_notification_response(|response, _| {
        if let Some(target) = Target::from_tag(&response.tag) {
            CLICKS.with(|clicks| clicks.borrow_mut().push_back(target));
        }
    });
    true
}

/// Gives the app's toasts and notification settings the Native Code logo: an
/// unpackaged app's AppUserModelID takes its icon from an image file named in
/// the registry. The logo is kept in `directory`.
pub fn register_app_icon(directory: &Path) -> Result<PathBuf, String> {
    let icon = directory.join("notification-icon.png");
    let logo = include_bytes!("../../assets/native-code.png");
    if std::fs::metadata(&icon).map(|file| file.len()).ok() != Some(logo.len() as u64) {
        std::fs::write(&icon, logo).map_err(|error| error.to_string())?;
    }
    // Tests must not point the user's registry at their temporary folders.
    if !cfg!(test) {
        set_app_icon_uri(&icon)?;
    }
    Ok(icon)
}

fn set_app_icon_uri(icon: &Path) -> Result<(), String> {
    use windows::Win32::Foundation::ERROR_SUCCESS;
    use windows::Win32::System::Registry::{HKEY_CURRENT_USER, REG_SZ, RegSetKeyValueW};
    use windows::core::PCWSTR;

    let subkey = wide(&format!(r"Software\Classes\AppUserModelId\{APP_ID}"));
    let name = wide("IconUri");
    let data = wide(&icon.to_string_lossy());
    let status = unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            PCWSTR(subkey.as_ptr()),
            PCWSTR(name.as_ptr()),
            REG_SZ.0,
            Some(data.as_ptr().cast()),
            std::mem::size_of_val(data.as_slice()) as u32,
        )
    };
    if status == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(format!("Windows error {}", status.0))
    }
}

pub fn permission() -> std::sync::mpsc::Receiver<Permission> {
    resolved(if os_notifications_enabled() {
        Permission::Granted
    } else {
        Permission::Denied
    })
}

/// Windows has no per-app authorization prompt: the user controls
/// notifications in Windows Settings, so this re-reads that state.
pub fn request_permission() -> std::sync::mpsc::Receiver<Permission> {
    permission()
}

pub fn show(
    app: &gpui::App,
    notification: Notification,
) -> std::sync::mpsc::Receiver<Result<(), String>> {
    if !os_notifications_enabled() {
        return resolved(Err("Notifications are disabled in Windows settings".into()));
    }
    let now = native_code_core::time::now_ms();
    let key = match Target::from_tag(&notification.tag) {
        Some(target) => format!("{}|{}", target.key(), notification.body),
        None => format!("{}|{}", notification.tag, notification.body),
    };
    let allowed = GATE.with(|gate| gate.borrow_mut().allow(&key, now));
    if !allowed {
        return resolved(Ok(()));
    }
    let title = if notification.subtitle.trim().is_empty() {
        APP_NAME.to_string()
    } else {
        notification.subtitle.trim().to_string()
    };
    app.show_system_notification(gpui::SystemNotification {
        tag: notification.tag.into(),
        title: title.into(),
        body: notification.body.into(),
        actions: Vec::new(),
        image: notification.image,
    });
    resolved(Ok(()))
}

pub fn drain_clicks() -> Vec<Target> {
    CLICKS.with(|clicks| clicks.borrow_mut().drain(..).collect())
}

pub fn set_dock_badge(_: usize) {}

pub fn dismiss(app: &gpui::App, tag: &str) {
    app.dismiss_system_notification(tag);
}

pub fn open_settings() -> Result<(), String> {
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    use windows::core::PCWSTR;

    let operation = wide("open");
    let target = wide("ms-settings:notifications");
    let result = unsafe {
        ShellExecuteW(
            None,
            PCWSTR(operation.as_ptr()),
            PCWSTR(target.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    if result.0 as isize > 32 {
        Ok(())
    } else {
        Err("Windows notification settings could not be opened".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{SystemNotificationResponse, TestAppContext};

    fn reset() {
        CLICKS.with(|clicks| clicks.borrow_mut().clear());
        GATE.with(|gate| *gate.borrow_mut() = NotificationGate::default());
        OS_ENABLED_OVERRIDE.with(|enabled| enabled.set(Some(true)));
    }

    #[test]
    fn os_settings_decision_respects_master_and_per_app_switches() {
        assert!(notifications_enabled_by_os(None, None));
        assert!(notifications_enabled_by_os(Some(1), Some(1)));
        assert!(!notifications_enabled_by_os(Some(0), Some(1)));
        assert!(!notifications_enabled_by_os(Some(1), Some(0)));
        assert!(!notifications_enabled_by_os(Some(0), None));
    }

    #[gpui::test]
    fn toasts_use_the_platform_identity_dedupe_rate_limit_and_route_clicks(
        cx: &mut TestAppContext,
    ) {
        reset();
        cx.update(|cx| {
            assert!(initialize(cx));
            let first = show(
                cx,
                Notification {
                    tag: "native-code-session:42:1".into(),
                    subtitle: "Review PR".into(),
                    body: "The review finished".into(),
                    image: None,
                    sound: true,
                },
            );
            assert!(first.try_recv().unwrap().is_ok());
        });
        assert_eq!(
            cx.app_identity(),
            Some(("NativeCode.NativeCode".into(), "Native Code".into()))
        );
        let delivered = cx.delivered_system_notifications();
        assert_eq!(delivered.len(), 1);
        assert_eq!(delivered[0].tag, "native-code-session:42:1");
        assert_eq!(delivered[0].title, "Review PR");
        assert_eq!(delivered[0].body, "The review finished");
        assert!(delivered[0].actions.is_empty());

        // The same target and body is deduplicated while the gate window holds.
        cx.update(|cx| {
            let duplicate = show(
                cx,
                Notification {
                    tag: "native-code-session:42:2".into(),
                    subtitle: "Review PR".into(),
                    body: "The review finished".into(),
                    image: None,
                    sound: true,
                },
            );
            assert!(duplicate.try_recv().unwrap().is_ok());
        });
        assert_eq!(cx.shown_system_notifications().len(), 1);

        // A different notification inside the rate interval is suppressed too.
        cx.update(|cx| {
            let _ = show(
                cx,
                Notification {
                    tag: "native-code-session:43:1".into(),
                    subtitle: "Other thread".into(),
                    body: "Needs approval".into(),
                    image: None,
                    sound: true,
                },
            );
        });
        assert_eq!(cx.shown_system_notifications().len(), 1);

        // An OS-level disable degrades cleanly with an error, not a toast.
        OS_ENABLED_OVERRIDE.with(|enabled| enabled.set(Some(false)));
        cx.update(|cx| {
            let result = show(
                cx,
                Notification {
                    tag: "native-code-session:44:1".into(),
                    subtitle: "Blocked".into(),
                    body: "Should not show".into(),
                    image: None,
                    sound: false,
                },
            );
            assert!(result.try_recv().unwrap().is_err());
        });
        assert_eq!(cx.shown_system_notifications().len(), 1);
        OS_ENABLED_OVERRIDE.with(|enabled| enabled.set(Some(true)));

        // Clicking the toast queues the session target for the shell poll.
        cx.simulate_system_notification_response(SystemNotificationResponse {
            tag: "native-code-session:42:1".into(),
            action_id: None,
        });
        assert_eq!(drain_clicks(), vec![Target::Session(42)]);
        assert!(drain_clicks().is_empty());
        reset();
    }

    #[test]
    fn the_app_logo_is_written_once_for_the_toast_header() {
        let directory = std::env::temp_dir().join(format!(
            "native-code-notification-icon-{}-{}",
            std::process::id(),
            native_code_core::time::now_ms()
        ));
        std::fs::create_dir_all(&directory).unwrap();
        let icon = register_app_icon(&directory).unwrap();
        assert_eq!(icon.parent(), Some(directory.as_path()));
        assert!(std::fs::read(&icon).unwrap().starts_with(b"\x89PNG"));
        let written = std::fs::metadata(&icon).unwrap().modified().unwrap();
        assert_eq!(register_app_icon(&directory).unwrap(), icon);
        assert_eq!(
            std::fs::metadata(&icon).unwrap().modified().unwrap(),
            written
        );
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[gpui::test]
    fn permission_reports_granted_and_denied_for_os_settings(cx: &mut TestAppContext) {
        reset();
        assert_eq!(permission().try_recv().unwrap(), Permission::Granted);
        OS_ENABLED_OVERRIDE.with(|enabled| enabled.set(Some(false)));
        assert_eq!(permission().try_recv().unwrap(), Permission::Denied);
        assert_eq!(request_permission().try_recv().unwrap(), Permission::Denied);
        reset();
        let _ = cx;
    }
}
