//! System-wide hotkey registration.
//!
//! On Windows a hidden message window owned by the UI thread receives
//! `WM_HOTKEY` from `RegisterHotKey`; GPUI's existing message pump dispatches
//! it, so there is no polling thread. Dropping a registration unregisters the
//! key and destroys its hidden window. Linux grabs the key from the X server and
//! macOS asks HIToolbox for it.

/// A parsed shortcut: Win32 virtual-key code plus `MOD_*` flags.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Shortcut {
    pub modifiers: u32,
    pub key: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum HotkeyError {
    MissingModifier,
    MissingKey,
    Unsupported(String),
    /// Another application already owns the shortcut.
    Conflict,
    /// Any other system failure, with its error code when available.
    Unavailable(u32),
    /// The desktop does not let apps register shortcuts.
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    NoGlobalShortcuts,
}

impl HotkeyError {
    /// What to tell the user about `feature`, which asked for the shortcut.
    pub(crate) fn user_message(&self, feature: &str) -> String {
        match self {
            Self::MissingModifier => {
                format!("{feature} needs a modifier key (for example Alt+Q). Choose another shortcut in Settings → Keybindings.")
            }
            Self::MissingKey => {
                "The shortcut has no key (for example Alt+Q). Choose another shortcut in Settings → Keybindings.".into()
            }
            Self::Unsupported(key) => format!(
                "The shortcut key “{key}” is not supported for {feature}. Choose another in Settings → Keybindings."
            ),
            Self::Conflict => {
                "That shortcut is already in use by another app. Free it and press Retry, or choose another in Settings → Keybindings.".into()
            }
            Self::Unavailable(code) => format!(
                "The system could not register the {feature} shortcut (error {code}). Press Retry or choose another in Settings → Keybindings."
            ),
            Self::NoGlobalShortcuts => {
                format!("Wayland does not let apps register a shortcut for every app. Use an X11 session for {feature}.")
            }
        }
    }
}

/// Parses the same lowercase `ctrl-alt-q` chord strings Native Code stores in
/// `Preferences::keybindings` (as produced by GPUI's `Keystroke::unparse`).
pub(crate) fn parse_shortcut(shortcut: &str) -> Result<Shortcut, HotkeyError> {
    let shortcut = shortcut.trim();
    if shortcut.is_empty() {
        return Err(HotkeyError::MissingKey);
    }
    let mut modifiers = 0u32;
    let mut key = None;
    for part in shortcut.split('-') {
        let part = part.trim().to_ascii_lowercase();
        match part.as_str() {
            "" => continue,
            "ctrl" | "control" => modifiers |= 0x0002,
            "alt" | "option" => modifiers |= 0x0001,
            "shift" => modifiers |= 0x0004,
            "win" | "windows" | "super" | "cmd" | "command" | "platform" => modifiers |= 0x0008,
            _ => {
                if key.is_some() {
                    return Err(HotkeyError::Unsupported(part));
                }
                key = Some(part);
            }
        }
    }
    let key = key.ok_or(HotkeyError::MissingKey)?;
    let code = virtual_key(&key).ok_or(HotkeyError::Unsupported(key))?;
    if modifiers == 0 {
        return Err(HotkeyError::MissingModifier);
    }
    Ok(Shortcut {
        modifiers,
        key: code,
    })
}

fn virtual_key(key: &str) -> Option<u32> {
    let code = match key {
        "space" => 0x20,
        "tab" => 0x09,
        "enter" | "return" => 0x0D,
        "escape" | "esc" => 0x1B,
        "backspace" => 0x08,
        "delete" | "del" => 0x2E,
        "insert" | "ins" => 0x2D,
        "left" => 0x25,
        "up" => 0x26,
        "right" => 0x27,
        "down" => 0x28,
        "home" => 0x24,
        "end" => 0x23,
        "pageup" => 0x21,
        "pagedown" => 0x22,
        "minus" | "-" => 0xBD,
        "equal" | "=" | "plus" => 0xBB,
        "comma" => 0xBC,
        "period" | "." => 0xBE,
        "slash" => 0xBF,
        "backtick" => 0xC0,
        "bracketleft" => 0xDB,
        "bracketright" => 0xDD,
        "backslash" => 0xDC,
        "semicolon" => 0xBA,
        "quote" => 0xDE,
        other if other.len() == 1 => {
            let ch = other.chars().next()?;
            if ch.is_ascii_alphanumeric() {
                ch.to_ascii_uppercase() as u32
            } else {
                return None;
            }
        }
        other if other.starts_with('f') => {
            let number: u32 = other[1..].parse().ok()?;
            if (1..=24).contains(&number) {
                0x70 + number - 1
            } else {
                return None;
            }
        }
        _ => return None,
    };
    Some(code)
}

#[cfg(windows)]
mod platform {
    use super::{HotkeyError, parse_shortcut};
    use std::cell::RefCell;
    use std::collections::HashMap;
    use std::sync::OnceLock;
    use windows::Win32::Foundation::{
        ERROR_HOTKEY_ALREADY_REGISTERED, GetLastError, HINSTANCE, HWND, LPARAM, LRESULT, WPARAM,
    };
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        HOT_KEY_MODIFIERS, MOD_NOREPEAT, RegisterHotKey, UnregisterHotKey,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, RegisterClassW, WM_HOTKEY, WNDCLASSW,
        WS_EX_TOOLWINDOW,
    };
    use windows::core::PCWSTR;

    const HOTKEY_ID: i32 = 1;

    thread_local! {
        /// Senders for the hidden windows owned by this thread. The window
        /// procedure never borrows app state; it only forwards `WM_HOTKEY`.
        static SENDERS: RefCell<HashMap<isize, async_channel::Sender<()>>> =
            RefCell::new(HashMap::new());
    }

    static REGISTERED: OnceLock<Result<(), u32>> = OnceLock::new();

    /// A wide string with the trailing nul, in a fixed buffer.
    fn wide(text: &str, capacity: usize) -> Vec<u16> {
        let mut buffer = vec![0u16; capacity];
        for (slot, unit) in buffer
            .iter_mut()
            .zip(text.encode_utf16().take(capacity.saturating_sub(1)))
        {
            *slot = unit;
        }
        buffer
    }

    unsafe extern "system" fn window_procedure(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        if msg == WM_HOTKEY && wparam.0 as i32 == HOTKEY_ID {
            let key = hwnd.0 as isize;
            SENDERS.with(|senders| {
                if let Some(sender) = senders.borrow().get(&key) {
                    let _ = sender.try_send(());
                }
            });
            return LRESULT(0);
        }
        unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
    }

    pub(crate) struct Registration {
        hwnd: HWND,
        id: i32,
    }

    impl Registration {
        /// Registers `shortcut` on the calling thread. Must run on the thread
        /// that pumps messages (GPUI's UI thread); tests may call it from a
        /// worker thread because they only assert registration outcomes.
        pub(crate) fn new(
            shortcut: &str,
        ) -> Result<(Self, async_channel::Receiver<()>), HotkeyError> {
            let parsed = parse_shortcut(shortcut)?;
            let class = wide("NativeCode::Hotkeys", 32);
            let name = wide("Native Code Hotkeys", 32);
            let class_registered = REGISTERED.get_or_init(|| unsafe {
                let Ok(instance) = GetModuleHandleW(None) else {
                    return Err(GetLastError().0);
                };
                let window_class = WNDCLASSW {
                    hInstance: HINSTANCE(instance.0),
                    lpfnWndProc: Some(window_procedure),
                    lpszClassName: PCWSTR(class.as_ptr()),
                    ..Default::default()
                };
                if RegisterClassW(&window_class) == 0 {
                    Err(GetLastError().0)
                } else {
                    Ok(())
                }
            });
            if let Err(code) = class_registered {
                return Err(HotkeyError::Unavailable(*code));
            }
            let instance = unsafe { GetModuleHandleW(None) }
                .map_err(|_| HotkeyError::Unavailable(unsafe { GetLastError().0 }))?;
            let hwnd = unsafe {
                CreateWindowExW(
                    WS_EX_TOOLWINDOW,
                    PCWSTR(class.as_ptr()),
                    PCWSTR(name.as_ptr()),
                    Default::default(),
                    0,
                    0,
                    0,
                    0,
                    None,
                    None,
                    Some(HINSTANCE(instance.0)),
                    None,
                )
            }
            .map_err(|_| HotkeyError::Unavailable(unsafe { GetLastError().0 }))?;

            let (sender, receiver) = async_channel::bounded(1);
            SENDERS.with(|senders| {
                senders.borrow_mut().insert(hwnd.0 as isize, sender);
            });
            let modifiers = HOT_KEY_MODIFIERS(parsed.modifiers | MOD_NOREPEAT.0);
            if let Err(error) =
                unsafe { RegisterHotKey(Some(hwnd), HOTKEY_ID, modifiers, parsed.key) }
            {
                let code = unsafe { GetLastError() };
                let already = code == ERROR_HOTKEY_ALREADY_REGISTERED
                    || (error.code().0 as u32 & 0xFFFF) == ERROR_HOTKEY_ALREADY_REGISTERED.0;
                SENDERS.with(|senders| {
                    senders.borrow_mut().remove(&(hwnd.0 as isize));
                });
                unsafe {
                    let _ = DestroyWindow(hwnd);
                }
                return Err(if already {
                    HotkeyError::Conflict
                } else {
                    HotkeyError::Unavailable(code.0)
                });
            }
            Ok((
                Self {
                    hwnd,
                    id: HOTKEY_ID,
                },
                receiver,
            ))
        }
    }

    impl Drop for Registration {
        fn drop(&mut self) {
            unsafe {
                let _ = UnregisterHotKey(Some(self.hwnd), self.id);
                let _ = DestroyWindow(self.hwnd);
            }
            SENDERS.with(|senders| {
                senders.borrow_mut().remove(&(self.hwnd.0 as isize));
            });
        }
    }
}

#[cfg(target_os = "linux")]
#[path = "global_hotkey/linux.rs"]
mod platform;

#[cfg(target_os = "macos")]
#[path = "global_hotkey/macos.rs"]
mod platform;

pub(crate) use platform::Registration;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_alt_q_and_modifier_chords() {
        let alt_q = parse_shortcut("alt-q").unwrap();
        assert_eq!(alt_q.modifiers, 0x0001);
        assert_eq!(alt_q.key, 'Q' as u32);
        let chord = parse_shortcut("ctrl-alt-shift-space").unwrap();
        assert_eq!(chord.modifiers, 0x0002 | 0x0001 | 0x0004);
        assert_eq!(chord.key, 0x20);
        let win = parse_shortcut("win-shift-f12").unwrap();
        assert_eq!(win.modifiers, 0x0008 | 0x0004);
        assert_eq!(win.key, 0x7B);
        assert_eq!(parse_shortcut("ctrl-alt-q").unwrap().key, 'Q' as u32);
    }

    #[test]
    fn rejects_invalid_shortcuts_with_actionable_errors() {
        assert_eq!(parse_shortcut(""), Err(HotkeyError::MissingKey));
        assert_eq!(parse_shortcut("q"), Err(HotkeyError::MissingModifier));
        assert_eq!(parse_shortcut("alt-"), Err(HotkeyError::MissingKey));
        assert_eq!(
            parse_shortcut("alt-nope"),
            Err(HotkeyError::Unsupported("nope".into()))
        );
        assert_eq!(
            parse_shortcut("alt-f25"),
            Err(HotkeyError::Unsupported("f25".into()))
        );
        let message = HotkeyError::Conflict.user_message("Ask the screen");
        assert!(message.contains("already in use"));
        assert!(message.contains("Retry"));
        assert!(message.contains("Settings → Keybindings"));
        assert!(
            HotkeyError::Unavailable(5)
                .user_message("Ask the screen")
                .contains("error 5")
        );
    }

    #[cfg(windows)]
    #[test]
    fn windows_registration_reports_conflict_and_releases_on_drop() {
        // An uncommon chord keeps the test away from the app's Alt+Q default.
        let shortcut = "ctrl-alt-shift-f12";
        let first = match Registration::new(shortcut) {
            Ok((registration, receiver)) => (registration, receiver),
            Err(error) => {
                eprintln!("skipping real RegisterHotKey conflict test: {error:?}");
                return;
            }
        };
        let second = match Registration::new(shortcut) {
            Ok(_) => panic!("Windows allowed duplicate registration of {shortcut}"),
            Err(error) => error,
        };
        assert_eq!(second, HotkeyError::Conflict);
        drop(first);
        let third = Registration::new(shortcut);
        assert!(
            third.is_ok(),
            "dropping the registration must release the shortcut: {:?}",
            third.err()
        );
        drop(third);
    }
}
