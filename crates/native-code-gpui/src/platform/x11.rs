//! The X11 requests GPUI has no call for, on a connection of the app's own.
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::{error::Error, sync::LazyLock};
use x11rb::{
    connection::Connection,
    protocol::{
        randr::ConnectionExt as _,
        shape::{self, ConnectionExt as _},
        xproto::{
            AtomEnum, ClientMessageEvent, ClipOrdering, ConfigureWindowAux, ConnectionExt,
            EventMask, InputFocus, MapState, PropMode, Rectangle, UNMAP_NOTIFY_EVENT,
            UnmapNotifyEvent, Window,
        },
    },
    rust_connection::RustConnection,
    wrapper::ConnectionExt as _,
};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

struct Display {
    connection: RustConnection,
    root: Window,
    screen: usize,
}

static DISPLAY: LazyLock<Option<Display>> = LazyLock::new(|| {
    if super::wayland() {
        return None;
    }
    let (connection, screen) = x11rb::connect(None).ok()?;
    let root = connection.setup().roots[screen].root;
    Some(Display {
        connection,
        root,
        screen,
    })
});

fn display() -> Result<&'static Display> {
    DISPLAY.as_ref().ok_or_else(|| "no X11 display".into())
}

impl Display {
    fn atom(&self, name: &str) -> Result<u32> {
        let cookie = self.connection.intern_atom(false, name.as_bytes())?;
        Ok(cookie.reply()?.atom)
    }

    fn cardinals(&self, name: &str) -> Result<Vec<u32>> {
        let atom = self.atom(name)?;
        let reply = self
            .connection
            .get_property(false, self.root, atom, AtomEnum::CARDINAL, 0, 1024)?
            .reply()?;
        Ok(reply.value32().ok_or("unexpected format")?.collect())
    }

    /// Whether something blends windows. Without it a transparent one is black.
    fn composited(&self) -> Result<bool> {
        let manager = self.atom(&format!("_NET_WM_CM_S{}", self.screen))?;
        let owner = self.connection.get_selection_owner(manager)?.reply()?.owner;
        Ok(owner != x11rb::NONE)
    }
}

/// The window's X11 id, when GPUI runs on X11.
pub(crate) fn id(window: &gpui::Window) -> Option<Window> {
    match HasWindowHandle::window_handle(window).ok()?.as_raw() {
        RawWindowHandle::Xcb(handle) => Some(handle.window.get()),
        _ => None,
    }
}

fn log(action: &str, result: Result<()>) {
    if let Err(error) = result {
        log::warn!("X11 could not {action}: {error}");
    }
}

pub(crate) fn pointer_y() -> Option<i32> {
    let read = || -> Result<i32> {
        let display = display()?;
        let pointer = display.connection.query_pointer(display.root)?.reply()?;
        Ok(pointer.root_y.into())
    };
    read().ok()
}

/// The part of the primary monitor that panels leave free: left, top, right and
/// bottom pixels.
pub(crate) fn work_area() -> Option<[i32; 4]> {
    let read = || -> Result<[i32; 4]> {
        let display = display()?;
        let monitors = display
            .connection
            .randr_get_monitors(display.root, true)?
            .reply()?
            .monitors;
        let monitor = monitors
            .iter()
            .find(|monitor| monitor.primary)
            .or(monitors.first())
            .ok_or("no monitor")?;
        let (x, y) = (i32::from(monitor.x), i32::from(monitor.y));
        let monitor = [
            x,
            y,
            x + i32::from(monitor.width),
            y + i32::from(monitor.height),
        ];
        let areas = display.cardinals("_NET_WORKAREA").unwrap_or_default();
        let desktop = display
            .cardinals("_NET_CURRENT_DESKTOP")
            .ok()
            .and_then(|desktops| desktops.first().copied())
            .unwrap_or(0);
        Ok(free_area(monitor, &areas, desktop as usize))
    };
    read().ok()
}

/// `areas` holds x, y, width and height for each virtual desktop, over all
/// monitors together.
fn free_area(monitor: [i32; 4], areas: &[u32], desktop: usize) -> [i32; 4] {
    let (areas, _) = areas.as_chunks::<4>();
    let Some(area) = areas.get(desktop).or(areas.first()) else {
        return monitor;
    };
    let [x, y, width, height] = area.map(|value| value as i32);
    let free = [
        monitor[0].max(x),
        monitor[1].max(y),
        monitor[2].min(x + width),
        monitor[3].min(y + height),
    ];
    if free[0] < free[2] && free[1] < free[3] {
        free
    } else {
        monitor
    }
}

pub(crate) fn place(id: Window, x: i32, y: i32, width: u32, height: u32) {
    let place = || -> Result<()> {
        let bounds = ConfigureWindowAux::new()
            .x(x)
            .y(y)
            .width(width)
            .height(height);
        let connection = &display()?.connection;
        Ok(connection.configure_window(id, &bounds)?.check()?)
    };
    log("place a window", place());
}

/// Leaves only `pointer` of the window open to the pointer, and all of it when
/// `None`. Without a compositor only `drawn` shows: the rest would be black.
pub(crate) fn set_region(id: Window, pointer: Option<&[[i32; 4]]>, drawn: Option<&[[i32; 4]]>) {
    let set = || -> Result<()> {
        let display = display()?;
        let drawn = drawn.filter(|_| !display.composited().unwrap_or(true));
        for (kind, parts) in [(shape::SK::INPUT, pointer), (shape::SK::BOUNDING, drawn)] {
            let cookie = match parts {
                Some(parts) => {
                    let parts: Vec<_> = parts.iter().map(rectangle).collect();
                    display.connection.shape_rectangles(
                        shape::SO::SET,
                        kind,
                        ClipOrdering::UNSORTED,
                        id,
                        0,
                        0,
                        &parts,
                    )?
                }
                None => {
                    display
                        .connection
                        .shape_mask(shape::SO::SET, kind, id, 0, 0, x11rb::NONE)?
                }
            };
            cookie.check()?;
        }
        Ok(())
    };
    log("shape a window", set());
}

fn rectangle([left, top, right, bottom]: &[i32; 4]) -> Rectangle {
    Rectangle {
        x: *left as i16,
        y: *top as i16,
        width: (right - left).max(0) as u16,
        height: (bottom - top).max(0) as u16,
    }
}

pub(crate) fn focused() -> Option<Window> {
    let read = || -> Result<Window> { Ok(display()?.connection.get_input_focus()?.reply()?.focus) };
    // 0 and 1 stand for "none" and "whatever the pointer is on".
    read().ok().filter(|focus| *focus > 1)
}

/// Moves the keyboard to a window that is on screen.
pub(crate) fn focus(id: Window) {
    let focus = || -> Result<()> {
        let connection = &display()?.connection;
        let window = connection.get_window_attributes(id)?.reply()?;
        if window.map_state == MapState::VIEWABLE {
            connection
                .set_input_focus(InputFocus::PARENT, id, x11rb::CURRENT_TIME)?
                .check()?;
        }
        Ok(())
    };
    // The window may be gone by now, and that is fine.
    let _ = focus();
}

fn send_to_manager(display: &Display, event: impl Into<[u8; 32]>) -> Result<()> {
    let mask = EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY;
    let connection = &display.connection;
    Ok(connection
        .send_event(false, display.root, mask, event)?
        .check()?)
}

/// Takes the window manager's frame off a window that draws its own and keeps
/// it above the rest.
pub(crate) fn float(id: Window) {
    let float = || -> Result<()> {
        let display = display()?;
        let hints = display.atom("_MOTIF_WM_HINTS")?;
        display
            .connection
            .change_property32(PropMode::REPLACE, id, hints, hints, &[1 << 1, 0, 0, 0, 0])?
            .check()?;
        let state = display.atom("_NET_WM_STATE")?;
        let above = display.atom("_NET_WM_STATE_ABOVE")?;
        const ADD: u32 = 1;
        const FROM_APPLICATION: u32 = 1;
        let event = ClientMessageEvent::new(32, id, state, [ADD, above, 0, FROM_APPLICATION, 0]);
        send_to_manager(display, event)
    };
    log("float a window", float());
}

/// Withdraws or maps a window as ICCCM 4.1.4 asks: the synthetic event tells the
/// window manager to drop its frame and its taskbar entry instead of minimizing.
pub(crate) fn set_mapped(id: Window, mapped: bool) -> Result<()> {
    let display = display()?;
    if mapped {
        return Ok(display.connection.map_window(id)?.check()?);
    }
    display.connection.unmap_window(id)?.check()?;
    send_to_manager(
        display,
        UnmapNotifyEvent {
            response_type: UNMAP_NOTIFY_EVENT,
            sequence: 0,
            event: display.root,
            window: id,
            from_configure: false,
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_free_area_is_the_primary_monitor_without_the_panels() {
        let monitor = [0, 0, 1920, 1080];
        assert_eq!(free_area(monitor, &[], 0), monitor);
        // Two monitors side by side, a 32px bar on top; second desktop active.
        let areas = [0, 0, 3840, 1080, 0, 32, 3840, 1048];
        assert_eq!(free_area(monitor, &areas, 1), [0, 32, 1920, 1080]);
        assert_eq!(
            free_area([1920, 0, 3840, 1080], &areas, 1),
            [1920, 32, 3840, 1080]
        );
        // An area that misses the monitor says nothing about it.
        assert_eq!(free_area(monitor, &[5000, 0, 10, 10], 0), monitor);
        assert_eq!(free_area(monitor, &areas, 9), monitor);
    }

    #[test]
    fn window_parts_become_x11_rectangles() {
        let rect = rectangle(&[10, 20, 30, 25]);
        assert_eq!((rect.x, rect.y, rect.width, rect.height), (10, 20, 20, 5));
        assert_eq!(rectangle(&[10, 20, 5, 25]).width, 0);
    }
}
