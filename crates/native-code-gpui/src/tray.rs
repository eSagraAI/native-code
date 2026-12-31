//! Keeping Native Code alive in the notification area.
//!
//! The app owns a hidden message window and the notification-area icon; every
//! click travels back to the shell as a [`Command`] over a channel, so no
//! window procedure ever borrows the app. Linux publishes the same menu as a
//! StatusNotifierItem in `tray/linux.rs` and macOS puts it in the menu bar from
//! `tray/macos.rs`. Each platform exposes the same functions.
use std::cell::RefCell;

/// A tray action the shell performs on the main thread.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Command {
    /// Bring the workspace window back from the tray.
    Show,
    /// Hide the workspace window, keeping its threads alive.
    Hide,
    /// End the process for real.
    Quit,
    /// Focus a running thread.
    Session(i64),
    /// Open a Bot's chat.
    Bot(String),
    /// Open the Quick Composer, which only macOS has.
    #[cfg(target_os = "macos")]
    Composer,
}

/// What the tray menu and tooltip show, published by the shell.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Model {
    /// Whether the workspace window is on screen.
    pub shown: bool,
    /// Threads doing work, by session, with the titles the menu lists.
    pub threads: Vec<(i64, String)>,
    /// Bots doing work, by id, with their labels. The macOS menu lists them all.
    pub bots: Vec<(String, String)>,
}

impl Model {
    /// The tooltip: what is running, or that the app is only in the tray.
    #[cfg(any(not(target_os = "macos"), test))]
    pub(crate) fn tooltip(&self) -> String {
        let threads = self.threads.len();
        let bots = self.bots.len();
        let mut text = String::from("Native Code");
        if threads + bots == 0 {
            text.push_str(" · idle");
        } else {
            text.push_str(&format!(
                " · {threads} thread{}, {bots} bot{}",
                if threads == 1 { "" } else { "s" },
                if bots == 1 { "" } else { "s" }
            ));
        }
        text
    }
}

thread_local! {
    /// The menu the window procedure draws, written by the shell and read when
    /// the pointer opens the menu. Main thread only, like the icon itself.
    static MODEL: RefCell<Model> = RefCell::new(Model::default());
}

pub(crate) fn model() -> Model {
    MODEL.with(|model| model.borrow().clone())
}

fn store_model(model: Model) {
    MODEL.with(|slot| *slot.borrow_mut() = model);
}

/// Keeps the tray menu in step with hide/show commands that happen without a
/// shell render (closing the window to the tray, or clicking the icon).
pub(crate) fn set_shown(shown: bool) {
    MODEL.with(|slot| slot.borrow_mut().shown = shown);
}

#[cfg(target_os = "linux")]
#[path = "tray/linux.rs"]
mod platform;

#[cfg(target_os = "macos")]
#[path = "tray/macos.rs"]
mod platform;

#[cfg(windows)]
mod platform {
    use super::{Command, Model, store_model};
    use gpui::Window;
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use std::cell::{Cell, RefCell};
    use std::sync::OnceLock;
    use std::time::{Duration, Instant};
    use windows::Win32::Foundation::{HANDLE, HINSTANCE, HWND, LPARAM, LRESULT, POINT, WPARAM};
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::System::Threading::AttachThreadInput;
    use windows::Win32::UI::Shell::{
        NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP, NIIF_INFO, NIM_ADD, NIM_DELETE, NIM_MODIFY,
        NOTIFYICONDATAW, Shell_NotifyIconW,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DestroyWindow,
        GDI_IMAGE_TYPE, GetCursorPos, GetForegroundWindow, GetWindowThreadProcessId, IMAGE_FLAGS,
        IsWindow, IsWindowVisible, LoadImageW, MF_SEPARATOR, MF_STRING, PostMessageW,
        RegisterClassW, RegisterWindowMessageW, SW_HIDE, SW_RESTORE, SetForegroundWindow,
        ShowWindow, ShowWindowAsync, TPM_NONOTIFY, TPM_RETURNCMD, TPM_RIGHTBUTTON,
        TrackPopupMenuEx, WM_APP, WM_CONTEXTMENU, WM_LBUTTONDBLCLK, WM_LBUTTONUP, WM_NULL,
        WM_RBUTTONUP, WNDCLASSW, WS_EX_TOOLWINDOW,
    };
    use windows::core::PCWSTR;

    /// The icon's callback message. GPUI keeps `WM_USER + 1` through
    /// `WM_USER + 10` for itself, so the `WM_APP` range stays free.
    const WM_TRAY: u32 = WM_APP + 1;
    /// Fixed menu entries; the lists start above them.
    const ID_TOGGLE: usize = 1;
    const ID_QUIT: usize = 2;
    const ID_THREAD_BASE: usize = 100;
    const ID_BOT_BASE: usize = 10_000;
    /// `szTip` holds 128 code units, with its final nul.
    const TIP: usize = 127;

    struct Installed {
        hwnd: HWND,
        /// Broadcast when Explorer restarts; the icon has to be added again.
        taskbar_created: u32,
        sender: async_channel::Sender<Command>,
        tip: String,
    }

    thread_local! {
        /// The installed icon, reached from the window procedure.
        static ICON: RefCell<Option<Installed>> = const { RefCell::new(None) };
        /// The menu is modal and its loop keeps dispatching callback messages;
        /// guard against opening a second copy from `WM_RBUTTONUP` followed by
        /// `WM_CONTEXTMENU` (or the reverse) for the same right click.
        static MENU_OPEN: Cell<bool> = const { Cell::new(false) };
        static MENU_CLOSED_AT: RefCell<Option<Instant>> = const { RefCell::new(None) };
        /// Explorer reports a double click with `WM_LBUTTONDBLCLK` and then a
        /// trailing button-up; swallow that one so a double click does not
        /// toggle the window twice.
        static SWALLOW_UP_AT: Cell<Option<Instant>> = const { Cell::new(None) };
    }

    /// The class registers once per process; a second window reuses it.
    static REGISTERED: OnceLock<()> = OnceLock::new();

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

    fn hwnd_of(window: &Window) -> Option<HWND> {
        let handle = HasWindowHandle::window_handle(window).ok()?;
        match handle.as_raw() {
            RawWindowHandle::Win32(raw) => Some(HWND(raw.hwnd.get() as *mut core::ffi::c_void)),
            _ => None,
        }
    }

    /// Whether the workspace window is on screen, in Win32's terms.
    pub(crate) fn visible(window: &Window) -> bool {
        hwnd_of(window).is_some_and(|hwnd| unsafe { IsWindowVisible(hwnd).as_bool() })
    }

    /// Hides the window without destroying it: threads, terminals and child
    /// processes keep running, and the taskbar button goes away.
    pub(crate) fn hide(window: &Window) {
        if let Some(hwnd) = hwnd_of(window) {
            unsafe {
                let _ = ShowWindowAsync(hwnd, SW_HIDE);
            }
        }
    }

    /// Brings a hidden window back and focuses it. GPUI's own `activate` never
    /// shows a window, so the visibility change comes first. The click comes
    /// from Explorer, so another window may still own the foreground: attach
    /// briefly to its input thread before asking Windows to switch.
    pub(crate) fn show(window: &mut Window) {
        if let Some(hwnd) = hwnd_of(window) {
            unsafe {
                let _ = ShowWindow(hwnd, SW_RESTORE);
            }
            let _ = take_foreground(hwnd);
            window.activate_window();
        }
    }

    /// The icon the app already embeds as its resource (see `build.rs`).
    ///
    /// `MakeIntResource(1)` is the Win32 idiom for naming a resource by its id,
    /// not a pointer to memory, which is why the cast is deliberate.
    #[allow(clippy::manual_dangling_ptr)]
    fn icon() -> Option<HANDLE> {
        const IMAGE_ICON: GDI_IMAGE_TYPE = GDI_IMAGE_TYPE(1);
        const LR_DEFAULTCOLOR: IMAGE_FLAGS = IMAGE_FLAGS(0);
        const LR_SHARED: IMAGE_FLAGS = IMAGE_FLAGS(0x0000_8000);
        unsafe {
            // The icon lives in this executable (build.rs embeds id 1), so
            // load it from our own module rather than the system image.
            let module = GetModuleHandleW(None).ok()?;
            let mut loaded = LoadImageW(
                Some(HINSTANCE(module.0)),
                PCWSTR(1 as *const u16),
                IMAGE_ICON,
                0,
                0,
                LR_DEFAULTCOLOR | LR_SHARED,
            )
            .ok();
            if loaded.is_none() {
                loaded = LoadImageW(
                    Some(HINSTANCE(module.0)),
                    PCWSTR(1 as *const u16),
                    IMAGE_ICON,
                    32,
                    32,
                    LR_DEFAULTCOLOR,
                )
                .ok();
            }
            loaded
        }
    }

    unsafe extern "system" fn window_procedure(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        if msg == WM_TRAY {
            match lparam.0 as u32 {
                // A left click restores the window or sends it back; the menu
                // opens on the right button, as the notification area expects.
                WM_LBUTTONUP => {
                    let swallow = SWALLOW_UP_AT.with(|slot| {
                        let recent = slot
                            .get()
                            .is_some_and(|at| at.elapsed() < Duration::from_millis(600));
                        slot.set(None);
                        recent
                    });
                    if !swallow {
                        send(if super::model().shown {
                            Command::Hide
                        } else {
                            Command::Show
                        });
                    }
                    LRESULT(0)
                }
                WM_LBUTTONDBLCLK => {
                    SWALLOW_UP_AT.with(|slot| slot.set(Some(Instant::now())));
                    LRESULT(0)
                }
                WM_RBUTTONUP | WM_CONTEXTMENU => {
                    menu(hwnd);
                    LRESULT(0)
                }
                _ => LRESULT(0),
            }
        } else {
            let taskbar = ICON.with(|icon| icon.borrow().as_ref().map(|i| i.taskbar_created));
            if taskbar == Some(msg) && msg != 0 {
                // Explorer restarted: the icon has to be added again or it
                // disappears until the app relaunches.
                ICON.with(|icon| {
                    if let Some(icon) = icon.borrow().as_ref() {
                        add_icon(icon.hwnd, &icon.tip);
                    }
                });
                return LRESULT(0);
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
    }

    fn send(command: Command) {
        ICON.with(|icon| {
            if let Some(icon) = icon.borrow().as_ref() {
                let _ = icon.sender.try_send(command);
            }
        });
    }

    /// Runs one menu id: the fixed entries, or a thread or Bot by index.
    fn dispatch(command: usize) {
        let model = super::model();
        if command == ID_TOGGLE {
            send(if model.shown {
                Command::Hide
            } else {
                Command::Show
            });
        } else if command == ID_QUIT {
            send(Command::Quit);
        } else if command >= ID_BOT_BASE
            && let Some((id, _)) = model.bots.get(command - ID_BOT_BASE)
        {
            send(Command::Bot(id.clone()));
        } else if command >= ID_THREAD_BASE
            && let Some((id, _)) = model.threads.get(command - ID_THREAD_BASE)
        {
            send(Command::Session(*id));
        }
    }

    /// The context menu, rebuilt from the last model the shell published.
    /// Windows sends both `WM_RBUTTONUP` and `WM_CONTEXTMENU` for some right
    /// clicks; only one menu may open per click.
    fn menu(hwnd: HWND) {
        let skip = MENU_OPEN.with(Cell::get)
            || MENU_CLOSED_AT.with(|slot| {
                slot.borrow()
                    .is_some_and(|at| at.elapsed() < Duration::from_millis(250))
            });
        if skip {
            return;
        }
        MENU_OPEN.with(|open| open.set(true));
        let command = menu_inner(hwnd);
        MENU_OPEN.with(|open| open.set(false));
        MENU_CLOSED_AT.with(|slot| *slot.borrow_mut() = Some(Instant::now()));
        if command != 0 {
            dispatch(command);
        }
    }

    /// Brings `hwnd` to the foreground even when another process owns the
    /// foreground window. Windows only grants `SetForegroundWindow` to the
    /// foreground process or the receiver of the last input event; the tray
    /// callback arrives from Explorer, so briefly attach to the foreground
    /// thread's input queue while asking.
    fn take_foreground(hwnd: HWND) -> bool {
        unsafe {
            if GetForegroundWindow() == hwnd {
                return true;
            }
            let foreground = GetForegroundWindow();
            let foreground_thread = if foreground.0.is_null() {
                0
            } else {
                GetWindowThreadProcessId(foreground, None)
            };
            let own_thread = GetWindowThreadProcessId(hwnd, None);
            let attached = foreground_thread != 0
                && foreground_thread != own_thread
                && AttachThreadInput(own_thread, foreground_thread, true).as_bool();
            let _ = SetForegroundWindow(hwnd);
            if attached {
                let _ = AttachThreadInput(own_thread, foreground_thread, false);
            }
            GetForegroundWindow() == hwnd
        }
    }

    /// Builds and runs the popup menu; returns the chosen command id (0 when
    /// dismissed). The tray owner is a hidden message window, so whichever
    /// window was foreground before the menu gets it back when the menu ends.
    fn menu_inner(hwnd: HWND) -> usize {
        let model = super::model();
        unsafe {
            let Ok(menu) = CreatePopupMenu() else {
                return 0;
            };
            if model.threads.is_empty() {
                let title = wide("No threads running", 32);
                let _ = AppendMenuW(menu, MF_STRING, 0, PCWSTR(title.as_ptr()));
            }
            for (index, (_, title)) in model.threads.iter().take(8).enumerate() {
                let label = wide(title, 96);
                let _ = AppendMenuW(
                    menu,
                    MF_STRING,
                    ID_THREAD_BASE + index,
                    PCWSTR(label.as_ptr()),
                );
            }
            if !model.bots.is_empty() {
                let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
                for (index, (_, label)) in model.bots.iter().take(8).enumerate() {
                    let text = wide(label, 96);
                    let _ =
                        AppendMenuW(menu, MF_STRING, ID_BOT_BASE + index, PCWSTR(text.as_ptr()));
                }
            }
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
            let toggle = wide(
                if model.shown {
                    "Hide to tray"
                } else {
                    "Show Native Code"
                },
                32,
            );
            let _ = AppendMenuW(menu, MF_STRING, ID_TOGGLE, PCWSTR(toggle.as_ptr()));
            let quit = wide("Quit Native Code", 32);
            let _ = AppendMenuW(menu, MF_STRING, ID_QUIT, PCWSTR(quit.as_ptr()));
            let mut point = POINT::default();
            let _ = GetCursorPos(&mut point);
            // Without the foreground window the menu would not close when the
            // user clicks elsewhere.
            let previous = GetForegroundWindow();
            let _ = take_foreground(hwnd);
            let command = TrackPopupMenuEx(
                menu,
                (TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_NONOTIFY).0,
                point.x,
                point.y,
                hwnd,
                None,
            )
            .0 as usize;
            let _ = PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0));
            let _ = DestroyMenu(menu);
            // Never leave keyboard focus on the hidden tray window: return it
            // to the window the user was on before opening the menu. A chosen
            // command that opens one of our windows activates it on its own.
            if previous != hwnd
                && !previous.0.is_null()
                && IsWindow(Some(previous)).as_bool()
                && IsWindowVisible(previous).as_bool()
            {
                let _ = SetForegroundWindow(previous);
            }
            command
        }
    }

    fn add_icon(hwnd: HWND, tip: &str) {
        let mut data = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uID: 1,
            uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
            uCallbackMessage: WM_TRAY,
            ..Default::default()
        };
        if let Some(icon) = icon() {
            data.hIcon = windows::Win32::UI::WindowsAndMessaging::HICON(icon.0);
        }
        for (slot, unit) in data.szTip.iter_mut().zip(tip.encode_utf16().take(TIP)) {
            *slot = unit;
        }
        unsafe {
            let _ = Shell_NotifyIconW(NIM_ADD, &data);
        }
    }

    /// Creates the hidden message window and adds the icon. Must run on the
    /// main thread, inside GPUI's own message pump.
    pub(crate) fn start() -> Option<async_channel::Receiver<Command>> {
        let (sender, receiver) = async_channel::unbounded();
        let mut present = false;
        ICON.with(|icon| present = icon.borrow().is_some());
        if present {
            ICON.with(|icon| {
                if let Some(icon) = icon.borrow_mut().as_mut() {
                    icon.sender = sender;
                }
            });
            return Some(receiver);
        }
        unsafe {
            let Ok(instance) = GetModuleHandleW(None) else {
                return None;
            };
            let class = wide("NativeCode::Tray", 32);
            REGISTERED.get_or_init(|| {
                let window_class = WNDCLASSW {
                    hInstance: HINSTANCE(instance.0),
                    lpfnWndProc: Some(window_procedure),
                    lpszClassName: PCWSTR(class.as_ptr()),
                    ..Default::default()
                };
                RegisterClassW(&window_class);
            });
            let name = wide("Native Code", 32);
            let Ok(hwnd) = CreateWindowExW(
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
            ) else {
                return None;
            };
            let broadcast = wide("TaskbarCreated", 32);
            let taskbar_created = RegisterWindowMessageW(PCWSTR(broadcast.as_ptr()));
            ICON.with(|icon| {
                *icon.borrow_mut() = Some(Installed {
                    hwnd,
                    taskbar_created,
                    sender,
                    tip: String::new(),
                });
            });
            add_icon(hwnd, "Native Code");
        }
        Some(receiver)
    }

    /// Publishes the menu's contents and refreshes the tooltip.
    pub(crate) fn update(model: Model) {
        let tip = model.tooltip();
        let previous = super::model();
        store_model(model);
        if previous.threads == super::model().threads
            && previous.bots == super::model().bots
            && previous.shown == super::model().shown
        {
            return;
        }
        ICON.with(|icon| {
            let mut icon = icon.borrow_mut();
            let Some(icon) = icon.as_mut() else {
                return;
            };
            if icon.tip == tip {
                return;
            }
            icon.tip = tip.clone();
            let mut data = NOTIFYICONDATAW {
                cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
                hWnd: icon.hwnd,
                uID: 1,
                uFlags: NIF_TIP,
                ..Default::default()
            };
            for (slot, unit) in data.szTip.iter_mut().zip(tip.encode_utf16().take(TIP)) {
                *slot = unit;
            }
            unsafe {
                let _ = Shell_NotifyIconW(NIM_MODIFY, &data);
            }
        });
    }

    /// A balloon in the notification area: a turn finished while the window
    /// was hidden, or the app just moved to the tray for the first time.
    pub(crate) fn balloon(title: &str, body: &str) {
        ICON.with(|icon| {
            let icon = icon.borrow();
            let Some(icon) = icon.as_ref() else {
                return;
            };
            let mut data = NOTIFYICONDATAW {
                cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
                hWnd: icon.hwnd,
                uID: 1,
                uFlags: NIF_INFO,
                dwInfoFlags: NIIF_INFO,
                ..Default::default()
            };
            for (slot, unit) in data
                .szInfoTitle
                .iter_mut()
                .zip(title.encode_utf16().take(63))
            {
                *slot = unit;
            }
            for (slot, unit) in data.szInfo.iter_mut().zip(body.encode_utf16().take(255)) {
                *slot = unit;
            }
            unsafe {
                let _ = Shell_NotifyIconW(NIM_MODIFY, &data);
            }
        });
    }

    /// Removes the icon and the message window. Without this the notification
    /// area keeps a ghost icon until the pointer passes over it.
    /// Windows always has a notification area.
    pub(crate) fn available() -> bool {
        true
    }

    pub(crate) fn remove() {
        ICON.with(|icon| {
            if let Some(icon) = icon.borrow_mut().take() {
                unsafe {
                    let data = NOTIFYICONDATAW {
                        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
                        hWnd: icon.hwnd,
                        uID: 1,
                        ..Default::default()
                    };
                    let _ = Shell_NotifyIconW(NIM_DELETE, &data);
                    let _ = DestroyWindow(icon.hwnd);
                }
            }
        });
    }
}

pub(crate) use platform::{available, balloon, hide, remove, show, start, update, visible};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tooltip_counts_threads_and_bots() {
        let model = Model {
            threads: vec![(1, "Fix the tray".into())],
            bots: vec![("ghost".into(), "Ghost".into())],
            shown: true,
        };
        assert_eq!(model.tooltip(), "Native Code · 1 thread, 1 bot");
        assert_eq!(Model::default().tooltip(), "Native Code · idle");
    }

    #[test]
    fn publishing_keeps_threads_and_bots_apart() {
        store_model(Model {
            threads: vec![(7, "Fix the tray".into())],
            bots: vec![("ghost".into(), "Ghost".into())],
            ..Default::default()
        });
        let model = super::model();
        assert_eq!(model.threads[0].0, 7);
        assert_eq!(model.bots[0].1, "Ghost");
    }
}
