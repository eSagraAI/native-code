//! The AppKit and window server requests GPUI has no call for.
//!
//! Screen positions leave this module in pixels of the main screen, measured
//! down from its top left corner like on the other systems. AppKit counts
//! points up from the bottom.
use block2::RcBlock;
use objc2::{MainThreadMarker, rc::Retained, runtime::AnyObject};
use objc2_app_kit::{
    NSApplication, NSApplicationActivationOptions, NSEvent, NSEventMask, NSRunningApplication,
    NSScreen, NSTitlebarSeparatorStyle, NSView, NSWindow, NSWindowAnimationBehavior,
    NSWindowCollectionBehavior, NSWindowStyleMask, NSWorkspace,
};
use objc2_core_graphics::{CGPreflightScreenCaptureAccess, CGRequestScreenCaptureAccess};
use objc2_foundation::NSPoint;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::{cell::RefCell, ptr::NonNull};

pub(crate) fn ns_window(window: &gpui::Window) -> Option<Retained<NSWindow>> {
    let handle = HasWindowHandle::window_handle(window).ok()?;
    let RawWindowHandle::AppKit(appkit) = handle.as_raw() else {
        return None;
    };
    // SAFETY: GPUI's AppKit handle points at its live content view.
    let view = unsafe { &*appkit.ns_view.as_ptr().cast::<NSView>() };
    view.window()
}

/// A window's number, to find it later without holding on to it.
pub(crate) fn id(window: &gpui::Window) -> Option<isize> {
    ns_window(window)
        .map(|window| window.windowNumber())
        .filter(|number| *number > 0)
}

fn by_id(id: isize) -> Option<Retained<NSWindow>> {
    let mtm = MainThreadMarker::new()?;
    NSApplication::sharedApplication(mtm).windowWithWindowNumber(id)
}

/// The screen with the menu bar, whose bottom left corner is AppKit's origin.
fn main_screen() -> Option<Retained<NSScreen>> {
    NSScreen::screens(MainThreadMarker::new()?).firstObject()
}

pub(crate) fn pointer_y() -> Option<i32> {
    let screen = main_screen()?;
    let down = screen.frame().size.height - NSEvent::mouseLocation().y;
    Some((down * screen.backingScaleFactor()).round() as i32)
}

/// The main screen without the menu bar and the Dock: left, top, right, bottom.
pub(crate) fn work_area() -> Option<[i32; 4]> {
    let screen = main_screen()?;
    let (height, area) = (screen.frame().size.height, screen.visibleFrame());
    let scale = screen.backingScaleFactor();
    Some(
        [
            area.origin.x,
            height - area.origin.y - area.size.height,
            area.origin.x + area.size.width,
            height - area.origin.y,
        ]
        .map(|edge| (edge * scale).round() as i32),
    )
}

/// The dock paints a sliver of its window: AppKit's shadow, title bar
/// separator and titled frame would outline the empty rest of the rectangle
/// around it. A borderless non-activating panel draws none of that.
pub(crate) fn no_shadow(window: &gpui::Window) {
    if let Some(window) = ns_window(window) {
        window.setHasShadow(false);
        window.setTitlebarSeparatorStyle(NSTitlebarSeparatorStyle::None);
        window.setStyleMask(NSWindowStyleMask::Borderless | NSWindowStyleMask::NonactivatingPanel);
    }
}

/// Moves a window's top left corner, in pixels of the main screen.
pub(crate) fn place(id: isize, left: i32, top: i32) {
    let (Some(window), Some(screen)) = (by_id(id), main_screen()) else {
        return;
    };
    let scale = screen.backingScaleFactor();
    window.setFrameTopLeftPoint(NSPoint::new(
        f64::from(left) / scale,
        screen.frame().size.height - f64::from(top) / scale,
    ));
}

/// Where a window takes the pointer. AppKit only lets a window ignore it as a
/// whole, so the watch turns that on and off as the pointer crosses the region.
struct Region {
    window: isize,
    /// In window pixels from the top left; everything when `None`.
    parts: Option<Vec<[i32; 4]>>,
    watch: Vec<Retained<AnyObject>>,
}

thread_local! {
    static REGION: RefCell<Option<Region>> = const { RefCell::new(None) };
}

pub(crate) fn set_region(id: isize, parts: Option<Vec<[i32; 4]>>) {
    REGION.with(|region| {
        let mut region = region.borrow_mut();
        let region = region.get_or_insert_with(|| Region {
            window: id,
            parts: None,
            watch: watch_pointer(),
        });
        region.window = id;
        region.parts = parts;
    });
    follow_pointer();
}

/// Reports every pointer move, over this app and over the others. Unlike keys,
/// pointer events need no permission.
fn watch_pointer() -> Vec<Retained<AnyObject>> {
    let moves = NSEventMask::MouseMoved | NSEventMask::LeftMouseDragged | NSEventMask::LeftMouseUp;
    let elsewhere = RcBlock::new(|_: NonNull<NSEvent>| follow_pointer());
    let here = RcBlock::new(|event: NonNull<NSEvent>| -> *mut NSEvent {
        follow_pointer();
        event.as_ptr()
    });
    [
        NSEvent::addGlobalMonitorForEventsMatchingMask_handler(moves, &elsewhere),
        // SAFETY: the handler returns the event it was given.
        unsafe { NSEvent::addLocalMonitorForEventsMatchingMask_handler(moves, &here) },
    ]
    .into_iter()
    .flatten()
    .collect()
}

fn follow_pointer() {
    REGION.with(|slot| {
        let Ok(mut slot) = slot.try_borrow_mut() else {
            return;
        };
        let Some(region) = slot.as_ref() else {
            return;
        };
        let Some(window) = by_id(region.window) else {
            for monitor in &region.watch {
                // SAFETY: the tokens `watch_pointer` got from AppKit.
                unsafe { NSEvent::removeMonitor(monitor) };
            }
            *slot = None;
            return;
        };
        // A drag keeps the window it started on.
        if NSEvent::pressedMouseButtons() != 0 {
            return;
        }
        let (frame, pointer) = (window.frame(), NSEvent::mouseLocation());
        let scale = window.backingScaleFactor();
        let inside = region.parts.as_ref().is_none_or(|parts| {
            within(
                parts,
                (pointer.x - frame.origin.x) * scale,
                (frame.origin.y + frame.size.height - pointer.y) * scale,
            )
        });
        if window.ignoresMouseEvents() == inside {
            window.setIgnoresMouseEvents(!inside);
        }
    });
}

fn within(parts: &[[i32; 4]], x: f64, y: f64) -> bool {
    parts.iter().any(|[left, top, right, bottom]| {
        (f64::from(*left)..f64::from(*right)).contains(&x)
            && (f64::from(*top)..f64::from(*bottom)).contains(&y)
    })
}

/// Stretches a pop-up over its whole screen, menu bar included, without the
/// frame and rounded corners AppKit gives titled windows.
pub(crate) fn cover_screen(window: &gpui::Window, cx: &gpui::App) {
    let Some(window) = ns_window(window) else {
        return;
    };
    window.setStyleMask(NSWindowStyleMask::Borderless | NSWindowStyleMask::NonactivatingPanel);
    window.setHasShadow(false);
    window.setAnimationBehavior(NSWindowAnimationBehavior::None);
    window.setCollectionBehavior(
        NSWindowCollectionBehavior::CanJoinAllSpaces
            | NSWindowCollectionBehavior::FullScreenAuxiliary
            | NSWindowCollectionBehavior::Stationary
            | NSWindowCollectionBehavior::IgnoresCycle,
    );
    // GPUI updates the window when AppKit reports the new size, which fails
    // while the window is still being built.
    cx.foreground_executor()
        .spawn(async move {
            if let Some(screen) = window.screen() {
                window.setFrame_display(screen.frame(), true);
            }
        })
        .detach();
}

/// Who has the keyboard: another app by its process, or one of our windows by
/// its number, kept apart by the sign.
pub(crate) fn focused() -> Option<isize> {
    let app = NSApplication::sharedApplication(MainThreadMarker::new()?);
    if app.isActive() {
        return app.keyWindow().map(|window| -window.windowNumber());
    }
    NSWorkspace::sharedWorkspace()
        .frontmostApplication()
        .map(|app| app.processIdentifier() as isize)
}

pub(crate) fn focus(who: isize) {
    if who < 0 {
        if let Some(window) = by_id(-who).filter(|window| window.isVisible()) {
            window.makeKeyAndOrderFront(None);
        }
        return;
    }
    if let Some(app) = i32::try_from(who)
        .ok()
        .and_then(NSRunningApplication::runningApplicationWithProcessIdentifier)
    {
        app.activateWithOptions(NSApplicationActivationOptions::empty());
    }
}

/// Whether macOS lets the app read what other apps draw.
pub(crate) fn reads_screen() -> bool {
    CGPreflightScreenCaptureAccess()
}

/// Asks for that permission. macOS shows its own dialog the first time only,
/// and lists the app in System Settings from then on.
pub(crate) fn ask_to_read_screen() {
    CGRequestScreenCaptureAccess();
}

#[cfg(test)]
mod tests {
    use super::within;

    #[test]
    fn only_the_drawn_parts_take_the_pointer() {
        let parts = [[10, 10, 20, 20], [30, 0, 40, 5]];
        assert!(within(&parts, 10., 19.9));
        assert!(within(&parts, 35., 0.));
        assert!(!within(&parts, 20., 15.));
        assert!(!within(&parts, 25., 2.));
        assert!(!within(&[], 0., 0.));
    }
}
