//! System-wide hotkeys on X11: a passive key grab on the root window, read by a
//! thread that owns its connection. Wayland gives apps no such grab, so there
//! the registration says so instead of pretending to work.
use super::{HotkeyError, parse_shortcut};
use std::{sync::Arc, thread::JoinHandle};
use x11rb::{
    connection::Connection,
    errors::ReplyError,
    protocol::{
        ErrorKind, Event,
        xproto::{
            AtomEnum, ClientMessageEvent, ConnectionExt, CreateWindowAux, EventMask, GrabMode,
            ModMask, Window, WindowClass,
        },
    },
    rust_connection::RustConnection,
};

/// Caps Lock and Num Lock are modifiers to X11: a grab has to name every
/// combination the shortcut should work under.
const LOCKS: [u16; 4] = [0, 1 << 1, 1 << 4, 1 << 1 | 1 << 4];

pub(crate) struct Registration {
    connection: Arc<RustConnection>,
    window: Window,
    thread: Option<JoinHandle<()>>,
}

impl Registration {
    pub(crate) fn new(shortcut: &str) -> Result<(Self, async_channel::Receiver<()>), HotkeyError> {
        let parsed = parse_shortcut(shortcut)?;
        if crate::platform::wayland() {
            return Err(HotkeyError::NoGlobalShortcuts);
        }
        let failed = |_| HotkeyError::Unavailable(0);
        let (connection, screen) =
            RustConnection::connect(None).map_err(|_| HotkeyError::Unavailable(0))?;
        let root = connection.setup().roots[screen].root;
        let keycode = keycode(&connection, keysym(parsed.key))
            .ok_or_else(|| HotkeyError::Unsupported(shortcut.to_owned()))?;
        let modifiers = modifier_mask(parsed.modifiers);

        let window = connection
            .generate_id()
            .map_err(|_| HotkeyError::Unavailable(0))?;
        connection
            .create_window(
                0,
                window,
                root,
                0,
                0,
                1,
                1,
                0,
                WindowClass::INPUT_ONLY,
                0,
                &CreateWindowAux::new(),
            )
            .map_err(failed)?;
        for lock in LOCKS {
            let grab = connection
                .grab_key(
                    false,
                    root,
                    modifiers | ModMask::from(lock),
                    keycode,
                    GrabMode::ASYNC,
                    GrabMode::ASYNC,
                )
                .map_err(failed)?;
            if let Err(error) = grab.check() {
                return Err(match error {
                    ReplyError::X11Error(error) if error.error_kind == ErrorKind::Access => {
                        HotkeyError::Conflict
                    }
                    ReplyError::X11Error(error) => {
                        HotkeyError::Unavailable(error.error_code.into())
                    }
                    _ => HotkeyError::Unavailable(0),
                });
            }
        }
        connection.flush().map_err(failed)?;

        let connection = Arc::new(connection);
        let (sender, receiver) = async_channel::bounded(1);
        let events = connection.clone();
        let thread = std::thread::Builder::new()
            .name("global-hotkey".into())
            .spawn(move || {
                // A held key repeats as release and press at the same instant.
                let mut released = None;
                while let Ok(event) = events.wait_for_event() {
                    match event {
                        Event::KeyPress(event) if released != Some(event.time) => {
                            let _ = sender.try_send(());
                        }
                        Event::KeyRelease(event) => released = Some(event.time),
                        Event::ClientMessage(event) if event.window == window => break,
                        _ => {}
                    }
                }
            })
            .map_err(|_| HotkeyError::Unavailable(0))?;
        Ok((
            Self {
                connection,
                window,
                thread: Some(thread),
            },
            receiver,
        ))
    }
}

impl Drop for Registration {
    fn drop(&mut self) {
        // The thread waits for events; a message to our own window wakes it.
        // Closing the connection afterwards releases the grabs.
        let stop = ClientMessageEvent::new(32, self.window, AtomEnum::ANY, [0u32; 5]);
        let sent = self
            .connection
            .send_event(false, self.window, EventMask::NO_EVENT, stop)
            .is_ok()
            && self.connection.flush().is_ok();
        if sent && let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// The `MOD_*` flags of a parsed shortcut as X11 modifiers.
fn modifier_mask(flags: u32) -> ModMask {
    [
        (0x0001, ModMask::M1),
        (0x0002, ModMask::CONTROL),
        (0x0004, ModMask::SHIFT),
        (0x0008, ModMask::M4),
    ]
    .into_iter()
    .filter(|(flag, _)| flags & flag != 0)
    .fold(ModMask::from(0u16), |mask, (_, bit)| mask | bit)
}

/// The X11 keysym of a Win32 virtual-key code, the shared shortcut format.
fn keysym(key: u32) -> u32 {
    match key {
        0x41..=0x5A => key + 0x20,
        0x70..=0x87 => 0xFFBE + (key - 0x70),
        0x08 => 0xFF08,
        0x09 => 0xFF09,
        0x0D => 0xFF0D,
        0x1B => 0xFF1B,
        0x21 => 0xFF55,
        0x22 => 0xFF56,
        0x23 => 0xFF57,
        0x24 => 0xFF50,
        0x25 => 0xFF51,
        0x26 => 0xFF52,
        0x27 => 0xFF53,
        0x28 => 0xFF54,
        0x2D => 0xFF63,
        0x2E => 0xFFFF,
        0xBA => 0x3B,
        0xBB => 0x3D,
        0xBC => 0x2C,
        0xBD => 0x2D,
        0xBE => 0x2E,
        0xBF => 0x2F,
        0xC0 => 0x60,
        0xDB => 0x5B,
        0xDC => 0x5C,
        0xDD => 0x5D,
        0xDE => 0x27,
        // Space and digits share their ASCII code.
        _ => key,
    }
}

/// The key that types `keysym` in the current layout.
fn keycode(connection: &RustConnection, keysym: u32) -> Option<u8> {
    let setup = connection.setup();
    let (first, last) = (setup.min_keycode, setup.max_keycode);
    let mapping = connection
        .get_keyboard_mapping(first, last - first + 1)
        .ok()?
        .reply()
        .ok()?;
    let per_key = usize::from(mapping.keysyms_per_keycode).max(1);
    mapping
        .keysyms
        .chunks(per_key)
        .position(|symbols| symbols.contains(&keysym))
        .and_then(|index| u8::try_from(index).ok())
        .map(|index| first + index)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_shortcuts_map_to_x11_keys_and_modifiers() {
        let parsed = parse_shortcut("ctrl-alt-shift-f12").unwrap();
        assert_eq!(keysym(parsed.key), 0xFFC9);
        assert_eq!(
            modifier_mask(parsed.modifiers),
            ModMask::CONTROL | ModMask::M1 | ModMask::SHIFT
        );
        assert_eq!(keysym(parse_shortcut("alt-q").unwrap().key), 'q' as u32);
        assert_eq!(keysym(parse_shortcut("alt-7").unwrap().key), '7' as u32);
        assert_eq!(keysym(parse_shortcut("alt-space").unwrap().key), 0x20);
        assert_eq!(
            modifier_mask(parse_shortcut("super-a").unwrap().modifiers),
            ModMask::M4
        );
    }

    /// Needs an X server; run under Xvfb with `--ignored`.
    #[test]
    #[ignore]
    fn x11_reports_a_conflict_and_releases_the_key_on_drop() {
        let shortcut = "ctrl-alt-shift-f12";
        let Ok((first, _events)) = Registration::new(shortcut) else {
            panic!("the first grab works");
        };
        assert_eq!(
            Registration::new(shortcut).err(),
            Some(HotkeyError::Conflict)
        );
        drop(first);
        assert!(Registration::new(shortcut).is_ok());
    }
}
