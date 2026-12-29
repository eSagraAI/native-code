//! What this desktop lets the app do. Features ask here instead of naming an
//! operating system, so a port fills in its answers in one place.
use gpui::{Window, WindowDecorations, WindowKind};

#[cfg(target_os = "macos")]
pub(crate) mod macos;
#[cfg(target_os = "linux")]
pub(crate) mod x11;

/// Whether the app runs as a Wayland client. GPUI picks its backend by the same
/// rule. Wayland apps cannot place windows, read the screen or grab keys.
pub(crate) fn wayland() -> bool {
    cfg!(all(target_os = "linux", not(test)))
        && std::env::var_os("WAYLAND_DISPLAY").is_some_and(|display| !display.is_empty())
}

/// Ask the screen: a global shortcut and a frozen copy of every monitor.
pub(crate) fn ask_screen() -> bool {
    !wayland()
}

/// Why Ask the screen has nothing to show, and what to do about it.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(crate) const SCREEN_DENIED: &str = "macOS has not allowed Native Code to read the screen. Turn it on in System Settings → Privacy & Security → Screen & System Audio Recording, then reopen Native Code.";

/// Whether the system lets the app read what other apps draw. Only macOS keeps
/// that behind a permission.
pub(crate) fn reads_screen() -> bool {
    #[cfg(all(target_os = "macos", not(test)))]
    return macos::reads_screen();
    #[cfg(not(all(target_os = "macos", not(test))))]
    true
}

/// Asks the system for that permission and opens where it is granted.
pub(crate) fn ask_to_read_screen(cx: &gpui::App) {
    #[cfg(target_os = "macos")]
    {
        macos::ask_to_read_screen();
        cx.open_url(
            "x-apple.systempreferences:com.apple.preference.security?Privacy_ScreenCapture",
        );
    }
    #[cfg(not(target_os = "macos"))]
    let _ = cx;
}

/// The dock: a window pinned to the side of the screen.
pub(crate) fn dock() -> bool {
    !wayland()
}

/// Whether the tray icon is wanted. On macOS it is a menu of its own: a window
/// closed there comes back from the Dock, with or without the icon.
pub(crate) fn tray(prefs: &crate::settings::Preferences) -> bool {
    if cfg!(target_os = "macos") {
        prefs.bot_menu_bar_icon
    } else {
        prefs.close_to_tray
    }
}

/// How a chat opens in a window of its own. Linux window managers neither focus
/// nor move a `PopUp`, so there it is a normal window that draws its own frame.
pub(crate) fn chat_window() -> (WindowKind, Option<WindowDecorations>) {
    if cfg!(target_os = "linux") {
        (WindowKind::Normal, Some(WindowDecorations::Client))
    } else {
        (WindowKind::PopUp, None)
    }
}

/// The icon X11 desktops show for a window that no installed `.desktop` file
/// claims: the AppImage and the tarball. Other systems read it elsewhere.
pub(crate) fn window_icon() -> Option<std::sync::Arc<image::RgbaImage>> {
    #[cfg(all(target_os = "linux", not(test)))]
    if !wayland() {
        static ICON: std::sync::LazyLock<Option<std::sync::Arc<image::RgbaImage>>> =
            std::sync::LazyLock::new(|| {
                let logo = include_bytes!("../assets/native-code.png");
                let logo = image::load_from_memory(logo).ok()?;
                let filter = image::imageops::FilterType::Lanczos3;
                Some(std::sync::Arc::new(
                    logo.resize_exact(64, 64, filter).to_rgba8(),
                ))
            });
        return ICON.clone();
    }
    None
}

/// Without a display GPUI would run with no windows at all, unseen.
pub(crate) fn require_display() {
    #[cfg(target_os = "linux")]
    if ["DISPLAY", "WAYLAND_DISPLAY"]
        .into_iter()
        .all(|name| std::env::var_os(name).is_none_or(|value| value.is_empty()))
    {
        eprintln!(
            "Native Code needs a desktop session: neither DISPLAY nor WAYLAND_DISPLAY is set."
        );
        std::process::exit(1);
    }
}

/// Hides Mesa's software Vulkan until `restore_vulkan`, so a computer without a
/// GPU draws through OpenGL. Before Mesa 24 the software Vulkan leaves windows
/// black or opens none. Whoever picked their own drivers keeps them.
#[cfg(target_os = "linux")]
pub(crate) fn hide_software_vulkan() {
    if VULKAN_DRIVERS
        .into_iter()
        .any(|name| std::env::var_os(name).is_some())
    {
        return;
    }
    let Some(drivers) = hardware_vulkan(&vulkan_drivers()) else {
        return;
    };
    for name in VULKAN_DRIVERS {
        // SAFETY: it runs on the main thread before GPUI starts, and the other
        // threads so far only read the environment through `std`, which locks it.
        unsafe { std::env::set_var(name, &drivers) };
    }
    HID_VULKAN.store(true, std::sync::atomic::Ordering::Relaxed);
}

/// Keeps what `hide_software_vulkan` set away from terminals and engines. GPUI
/// creates the renderer before it asks for the first window's contents.
#[cfg(target_os = "linux")]
pub(crate) fn restore_vulkan() {
    if HID_VULKAN.swap(false, std::sync::atomic::Ordering::Relaxed) {
        for name in VULKAN_DRIVERS {
            // SAFETY: removing a variable only moves pointers inside the block
            // the C library already owns; nothing a reader holds is freed.
            unsafe { std::env::remove_var(name) };
        }
    }
}

/// The variable current Vulkan loaders read and the one from before 1.3.207.
#[cfg(target_os = "linux")]
const VULKAN_DRIVERS: [&str; 2] = ["VK_DRIVER_FILES", "VK_ICD_FILENAMES"];

#[cfg(target_os = "linux")]
static HID_VULKAN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Every driver manifest where the Vulkan loader looks for them.
#[cfg(target_os = "linux")]
fn vulkan_drivers() -> Vec<std::path::PathBuf> {
    let list = |name: &str, default: &str| {
        let value = std::env::var_os(name).filter(|value| !value.is_empty());
        std::env::split_paths(&value.unwrap_or_else(|| default.into())).collect::<Vec<_>>()
    };
    let home = std::env::var("HOME").unwrap_or_default();
    [
        list("XDG_CONFIG_HOME", &format!("{home}/.config")),
        list("XDG_CONFIG_DIRS", "/etc/xdg"),
        vec!["/etc".into()],
        list("XDG_DATA_HOME", &format!("{home}/.local/share")),
        list("XDG_DATA_DIRS", "/usr/local/share:/usr/share"),
    ]
    .into_iter()
    .flatten()
    .filter_map(|folder| std::fs::read_dir(folder.join("vulkan/icd.d")).ok())
    .flat_map(|entries| entries.flatten().map(|entry| entry.path()))
    .filter(|path| {
        path.extension()
            .is_some_and(|extension| extension == "json")
    })
    .collect()
}

/// The drivers without Mesa's software one, as the loader wants them, or `None`
/// when it is not installed and there is nothing to hide.
#[cfg(target_os = "linux")]
fn hardware_vulkan(drivers: &[std::path::PathBuf]) -> Option<std::ffi::OsString> {
    let software = |path: &&std::path::PathBuf| {
        path.file_name()
            .is_some_and(|name| name.to_string_lossy().starts_with("lvp_icd"))
    };
    drivers.iter().find(software)?;
    let hardware = std::env::join_paths(drivers.iter().filter(|path| !software(path))).ok()?;
    // An empty list would mean "every driver" to the loader.
    Some(if hardware.is_empty() {
        "/dev/null".into()
    } else {
        hardware
    })
}

/// Ends the app when its first window cannot open. From a menu nobody sees
/// standard error, so Linux also says it in a notification.
pub(crate) fn no_window(error: &dyn std::fmt::Display) -> ! {
    let mut message = format!("Native Code could not open its window: {error}.");
    if cfg!(target_os = "linux") {
        message.push_str(
            " It needs Vulkan or OpenGL. On Debian and Ubuntu they come in \
             mesa-vulkan-drivers and libgl1-mesa-dri.",
        );
    }
    log::error!(target: "native_code_gpui::app_log", "{message}");
    eprintln!("{message}");
    #[cfg(target_os = "linux")]
    let _ = notify_rust::Notification::new()
        .appname("Native Code")
        .summary("Native Code could not start")
        .body(&message)
        .show();
    std::process::exit(1)
}

/// Names a window that draws its own header, for taskbars and window switchers.
pub(crate) fn name_window(window: &mut Window, current: &mut String, title: &str) {
    if current != title {
        window.set_window_title(title);
        *current = title.to_owned();
    }
}

/// Gives a pop-up the keyboard.
pub(crate) fn focus_popup(window: &Window) {
    window.activate_window();
    // Window managers ignore pop-ups, so nobody else moves the focus there.
    #[cfg(target_os = "linux")]
    if let Some(id) = x11::id(window) {
        x11::focus(id);
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::hardware_vulkan;
    use std::path::PathBuf;

    #[test]
    fn only_the_software_vulkan_driver_is_hidden() {
        let drivers = |names: &[&str]| -> Vec<PathBuf> {
            names
                .iter()
                .map(|name| PathBuf::from("/usr/share/vulkan/icd.d").join(name))
                .collect()
        };
        assert_eq!(hardware_vulkan(&drivers(&["radeon_icd.json"])), None);
        assert_eq!(
            hardware_vulkan(&drivers(&["lvp_icd.x86_64.json", "radeon_icd.json"])),
            Some("/usr/share/vulkan/icd.d/radeon_icd.json".into())
        );
        assert_eq!(
            hardware_vulkan(&drivers(&["lvp_icd.json"])),
            Some("/dev/null".into())
        );
    }
}
