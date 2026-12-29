//! System-wide hotkeys on macOS via HIToolbox; no Accessibility permission
//! needed. Every registration installs its own handler on the application, so
//! each one answers only to its own id and lets the others through.
use super::{HotkeyError, parse_shortcut};
use std::{
    ffi::c_void,
    ptr,
    sync::atomic::{AtomicU32, Ordering},
};

#[repr(C)]
struct EventType {
    class: u32,
    kind: u32,
}
#[repr(C)]
#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct HotKeyId {
    signature: u32,
    id: u32,
}
type Handler = unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void) -> i32;

#[link(name = "Carbon", kind = "framework")]
unsafe extern "C" {
    static kTISPropertyUnicodeKeyLayoutData: *const c_void;
    fn GetApplicationEventTarget() -> *mut c_void;
    fn InstallEventHandler(
        target: *mut c_void,
        handler: Handler,
        count: u32,
        types: *const EventType,
        data: *mut c_void,
        reference: *mut *mut c_void,
    ) -> i32;
    fn RemoveEventHandler(reference: *mut c_void) -> i32;
    fn GetEventParameter(
        event: *mut c_void,
        name: u32,
        wanted: u32,
        actual: *mut u32,
        size: usize,
        written: *mut usize,
        data: *mut c_void,
    ) -> i32;
    fn RegisterEventHotKey(
        code: u32,
        modifiers: u32,
        id: HotKeyId,
        target: *mut c_void,
        options: u32,
        reference: *mut *mut c_void,
    ) -> i32;
    fn UnregisterEventHotKey(reference: *mut c_void) -> i32;
    fn TISCopyCurrentASCIICapableKeyboardLayoutInputSource() -> *mut c_void;
    fn TISGetInputSourceProperty(source: *mut c_void, key: *const c_void) -> *mut c_void;
    fn LMGetKbdType() -> u8;
    fn UCKeyTranslate(
        layout: *const c_void,
        code: u16,
        action: u16,
        modifiers: u32,
        keyboard: u32,
        options: u32,
        dead_keys: *mut u32,
        capacity: usize,
        written: *mut usize,
        text: *mut u16,
    ) -> i32;
}
#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFDataGetBytePtr(data: *mut c_void) -> *const u8;
    fn CFRelease(value: *mut c_void);
}

const SIGNATURE: u32 = u32::from_be_bytes(*b"NCod");
const HOT_KEY_EXISTS: i32 = -9878;
const NOT_HANDLED: i32 = -9874;

struct Listener {
    id: HotKeyId,
    sender: async_channel::Sender<()>,
}

pub(crate) struct Registration {
    hotkey: *mut c_void,
    handler: *mut c_void,
    /// Read by the event handler until `drop` removes it.
    _listener: Box<Listener>,
}

unsafe extern "C" fn pressed(_: *mut c_void, event: *mut c_void, data: *mut c_void) -> i32 {
    // SAFETY: `data` is the registration's box, which outlives its handler, and
    // the parameter asked for has exactly the size of `HotKeyId`.
    unsafe {
        let listener = &*data.cast::<Listener>();
        let mut id = HotKeyId::default();
        let error = GetEventParameter(
            event,
            u32::from_be_bytes(*b"----"),
            u32::from_be_bytes(*b"hkid"),
            ptr::null_mut(),
            size_of::<HotKeyId>(),
            ptr::null_mut(),
            (&raw mut id).cast(),
        );
        if error != 0 || id != listener.id {
            return NOT_HANDLED;
        }
        let _ = listener.sender.try_send(());
    }
    0
}

impl Registration {
    /// Runs on GPUI's main thread, the only one HIToolbox delivers events to.
    pub(crate) fn new(shortcut: &str) -> Result<(Self, async_channel::Receiver<()>), HotkeyError> {
        static NEXT: AtomicU32 = AtomicU32::new(1);
        let parsed = parse_shortcut(shortcut)?;
        let code =
            keycode(parsed.key).ok_or_else(|| HotkeyError::Unsupported(shortcut.to_owned()))?;
        let (sender, receiver) = async_channel::bounded(1);
        let id = HotKeyId {
            signature: SIGNATURE,
            id: NEXT.fetch_add(1, Ordering::Relaxed),
        };
        let mut listener = Box::new(Listener { id, sender });
        let mut handler = ptr::null_mut();
        let mut hotkey = ptr::null_mut();
        // SAFETY: the pointers outlive the calls, and the handler's data is the
        // box this registration keeps.
        unsafe {
            let target = GetApplicationEventTarget();
            let event = EventType {
                class: u32::from_be_bytes(*b"keyb"),
                kind: 5,
            };
            let error = InstallEventHandler(
                target,
                pressed,
                1,
                &event,
                (&raw mut *listener).cast(),
                &mut handler,
            );
            if error != 0 {
                return Err(HotkeyError::Unavailable(error.unsigned_abs()));
            }
            // Exclusive: macOS says so when another app already owns the chord.
            let error = RegisterEventHotKey(
                code.into(),
                modifiers(parsed.modifiers),
                id,
                target,
                1,
                &mut hotkey,
            );
            if error != 0 {
                RemoveEventHandler(handler);
                return Err(if error == HOT_KEY_EXISTS {
                    HotkeyError::Conflict
                } else {
                    HotkeyError::Unavailable(error.unsigned_abs())
                });
            }
        }
        Ok((
            Self {
                hotkey,
                handler,
                _listener: listener,
            },
            receiver,
        ))
    }
}

impl Drop for Registration {
    fn drop(&mut self) {
        // SAFETY: both references came from the calls in `new`.
        unsafe {
            UnregisterEventHotKey(self.hotkey);
            RemoveEventHandler(self.handler);
        }
    }
}

/// Win32's `MOD_*` flags as Carbon's.
fn modifiers(flags: u32) -> u32 {
    [(0x0001, 2048), (0x0002, 4096), (0x0004, 512), (0x0008, 256)]
        .into_iter()
        .filter(|(flag, _)| flags & flag != 0)
        .fold(0, |all, (_, carbon)| all | carbon)
}

/// Where a Win32 virtual key sits on this keyboard. Letters and signs move with
/// the layout; the rest have a fixed place.
fn keycode(key: u32) -> Option<u16> {
    const FUNCTION: [u16; 20] = [
        122, 120, 99, 118, 96, 97, 98, 100, 101, 109, 103, 111, 105, 107, 113, 106, 64, 79, 80, 90,
    ];
    Some(match key {
        0x20 => 49,
        0x09 => 48,
        0x0D => 36,
        0x1B => 53,
        0x08 => 51,
        0x2E => 117,
        0x25 => 123,
        0x26 => 126,
        0x27 => 124,
        0x28 => 125,
        0x24 => 115,
        0x23 => 119,
        0x21 => 116,
        0x22 => 121,
        0x70..=0x83 => FUNCTION[(key - 0x70) as usize],
        _ => {
            let wanted = character(key)?;
            layout_keycode(wanted).or_else(|| ansi_keycode(wanted))?
        }
    })
}

fn character(key: u32) -> Option<char> {
    Some(match key {
        0x30..=0x39 | 0x41..=0x5A => char::from_u32(key)?.to_ascii_lowercase(),
        0xBD => '-',
        0xBB => '=',
        0xBC => ',',
        0xBE => '.',
        0xBF => '/',
        0xC0 => '`',
        0xDB => '[',
        0xDD => ']',
        0xDC => '\\',
        0xBA => ';',
        0xDE => '\'',
        _ => return None,
    })
}

fn ansi_keycode(wanted: char) -> Option<u16> {
    // Indexed by key code; a space marks the codes without a character.
    const ANSI: &str = "asdfhgzxcv bqweryt123465=97-80]ou[ip lj'k;\\,/nm.  `";
    ANSI.chars()
        .position(|key| key == wanted && key != ' ')
        .and_then(|code| u16::try_from(code).ok())
}

fn layout_keycode(wanted: char) -> Option<u16> {
    // The keyboard services abort when any other thread calls them.
    objc2::MainThreadMarker::new()?;
    // SAFETY: the layout bytes belong to `source`, released after the last use.
    unsafe {
        let source = TISCopyCurrentASCIICapableKeyboardLayoutInputSource();
        if source.is_null() {
            return None;
        }
        let data = TISGetInputSourceProperty(source, kTISPropertyUnicodeKeyLayoutData);
        let found = (!data.is_null())
            .then(|| CFDataGetBytePtr(data))
            .and_then(|layout| {
                (0..=50u16).find(|code| typed(layout.cast(), *code) == Some(wanted))
            });
        CFRelease(source);
        found
    }
}

/// What a key types on its own in `layout`.
///
/// # Safety
/// `layout` must point at a live `UCKeyboardLayout`.
unsafe fn typed(layout: *const c_void, code: u16) -> Option<char> {
    const DISPLAY: u16 = 3;
    const NO_DEAD_KEYS: u32 = 1;
    let (mut dead_keys, mut written, mut text) = (0u32, 0usize, [0u16; 4]);
    let error = unsafe {
        UCKeyTranslate(
            layout,
            code,
            DISPLAY,
            0,
            LMGetKbdType().into(),
            NO_DEAD_KEYS,
            &mut dead_keys,
            text.len(),
            &mut written,
            text.as_mut_ptr(),
        )
    };
    if error != 0 || written != 1 {
        return None;
    }
    char::from_u32(text[0].into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shortcuts_map_to_carbon_keys() {
        let code = |shortcut: &str| {
            let parsed = parse_shortcut(shortcut).unwrap();
            (keycode(parsed.key), modifiers(parsed.modifiers))
        };
        assert_eq!(code("alt-q"), (Some(12), 2048));
        assert_eq!(code("cmd-shift-space"), (Some(49), 256 | 512));
        assert_eq!(code("ctrl-minus"), (Some(27), 4096));
        assert_eq!(code("ctrl-backtick"), (Some(50), 4096));
        assert_eq!(code("alt-f12"), (Some(111), 2048));
        assert_eq!(code("alt-insert").0, None);
        assert_eq!(code("alt-f24").0, None);
    }

    #[test]
    fn every_letter_and_digit_has_a_place() {
        for key in ('a'..='z').chain('0'..='9') {
            assert!(ansi_keycode(key).is_some(), "{key}");
        }
        assert_eq!(ansi_keycode('m'), Some(46));
        assert_eq!(ansi_keycode('0'), Some(29));
        assert_eq!(ansi_keycode(' '), None);
    }
}
