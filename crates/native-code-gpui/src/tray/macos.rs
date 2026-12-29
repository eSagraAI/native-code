//! The menu bar icon on macOS. AppKit owns the menu's navigation and
//! accessibility; a click sends its [`Command`] like on the other systems.
//!
//! The Dock icon also brings a hidden window back (`shell::reopen`), so hiding
//! never depends on this icon being there.
use super::{Command, Model, set_shown, store_model};
use crate::platform::macos::ns_window;
use block2::RcBlock;
use gpui::Window;
use objc2::{
    AnyThread, DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send,
    rc::Retained,
    runtime::{AnyObject, NSObjectProtocol, ProtocolObject},
    sel,
};
use objc2_app_kit::{
    NSApplication, NSImage, NSMenu, NSMenuItem, NSStatusBar, NSStatusItem, NSWindow,
    NSWindowDidExitFullScreenNotification, NSWindowStyleMask,
};
use objc2_foundation::{NSData, NSNotification, NSNotificationCenter, NSSize, NSString};
use std::{
    cell::{Cell, RefCell},
    ptr::NonNull,
    rc::Rc,
};

struct Action {
    command: Command,
    commands: async_channel::Sender<Command>,
}

define_class!(
    #[unsafe(super(NSMenuItem))]
    #[name = "NativeCodeTrayItem"]
    #[thread_kind = MainThreadOnly]
    #[ivars = Action]
    struct Item;
    impl Item {
        #[unsafe(method(runTrayCommand:))]
        fn run(&self, _: Option<&AnyObject>) {
            let action = self.ivars();
            let _ = action.commands.try_send(action.command.clone());
        }
    }
);

impl Item {
    fn new(mtm: MainThreadMarker, title: &str, action: Action) -> Retained<Self> {
        let this = mtm.alloc().set_ivars(action);
        let item: Retained<Self> = unsafe {
            msg_send![
                super(this),
                initWithTitle: &*NSString::from_str(title),
                action: Some(sel!(runTrayCommand:)),
                keyEquivalent: &*NSString::new(),
            ]
        };
        // The menu retains its items, so the target outlives every click.
        unsafe { item.setTarget(Some(&item)) };
        item
    }
}

struct Installed {
    item: Retained<NSStatusItem>,
    commands: async_channel::Sender<Command>,
    drawn: Option<Model>,
}

impl Drop for Installed {
    fn drop(&mut self) {
        NSStatusBar::systemStatusBar().removeStatusItem(&self.item);
    }
}

thread_local! {
    static ICON: RefCell<Option<Installed>> = const { RefCell::new(None) };
}

/// Puts the icon in the menu bar and returns the channel its menu writes to.
pub(crate) fn start() -> Option<async_channel::Receiver<Command>> {
    let mtm = MainThreadMarker::new()?;
    let item = NSStatusBar::systemStatusBar().statusItemWithLength(-1.);
    let button = item.button(mtm)?;
    let data = NSData::with_bytes(include_bytes!(
        "../../../../assets/branding/native-code-menubar.png"
    ));
    if let Some(image) = NSImage::initWithData(NSImage::alloc(), &data) {
        image.setSize(NSSize::new(18., 18.));
        image.setTemplate(true);
        button.setImage(Some(&image));
    } else {
        button.setTitle(&NSString::from_str("NC"));
    }
    let (commands, receiver) = async_channel::unbounded();
    ICON.with(|slot| {
        *slot.borrow_mut() = Some(Installed {
            item,
            commands,
            drawn: None,
        });
    });
    redraw();
    Some(receiver)
}

pub(crate) fn remove() {
    ICON.with(|slot| slot.borrow_mut().take());
}

/// A hidden window always has the Dock icon to come back from.
pub(crate) fn available() -> bool {
    true
}

pub(crate) fn update(model: Model) {
    store_model(model);
    redraw();
}

/// Rebuilds the menu when what it lists changed.
fn redraw() {
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    let model = super::model();
    ICON.with(|slot| {
        let mut slot = slot.borrow_mut();
        let Some(icon) = slot
            .as_mut()
            .filter(|icon| icon.drawn.as_ref() != Some(&model))
        else {
            return;
        };
        if let Some(button) = icon.item.button(mtm) {
            button.setToolTip(Some(&NSString::from_str(&tooltip(&model))));
        }
        icon.item.setMenu(Some(&build(mtm, &model, &icon.commands)));
        icon.drawn = Some(model);
    });
}

/// Only the threads are at work: the menu lists every Bot.
fn tooltip(model: &Model) -> String {
    match model.threads.len() {
        0 => "Native Code".into(),
        1 => "Native Code · 1 thread working".into(),
        count => format!("Native Code · {count} threads working"),
    }
}

fn build(
    mtm: MainThreadMarker,
    model: &Model,
    commands: &async_channel::Sender<Command>,
) -> Retained<NSMenu> {
    let menu = NSMenu::new(mtm);
    menu.setAutoenablesItems(false);
    let entry = |title: &str, command: Command| {
        let commands = commands.clone();
        menu.addItem(&Item::new(mtm, title, Action { command, commands }));
    };
    let separator = || menu.addItem(&NSMenuItem::separatorItem(mtm));
    if model.shown {
        entry("Hide Native Code", Command::Hide);
    } else {
        entry("Show Native Code", Command::Show);
    }
    entry("Quick Composer", Command::Composer);
    if !model.threads.is_empty() {
        separator();
        for (id, title) in &model.threads {
            entry(title, Command::Session(*id));
        }
    }
    if !model.bots.is_empty() {
        separator();
        for (id, label) in &model.bots {
            entry(label, Command::Bot(id.clone()));
        }
    }
    separator();
    entry("Quit Native Code", Command::Quit);
    menu
}

/// Whether the workspace window is on screen: not hidden, nor in the Dock.
pub(crate) fn visible(window: &Window) -> bool {
    ns_window(window).is_some_and(|window| window.isVisible())
}

/// Takes the window off the screen and leaves the app running in the Dock.
pub(crate) fn hide(window: &Window) {
    let Some(window) = ns_window(window) else {
        return;
    };
    if window.styleMask().contains(NSWindowStyleMask::FullScreen) {
        // Hidden in full screen it would leave its black space behind.
        after_full_screen(&window, |window| window.orderOut(None));
        window.toggleFullScreen(None);
    } else {
        window.orderOut(None);
    }
    set_shown(false);
    redraw();
}

type Observer = Rc<Cell<Option<Retained<ProtocolObject<dyn NSObjectProtocol>>>>>;

fn after_full_screen(window: &Retained<NSWindow>, act: impl Fn(&NSWindow) + 'static) {
    let center = NSNotificationCenter::defaultCenter();
    let observer = Observer::default();
    let done = observer.clone();
    let target = window.clone();
    let block = RcBlock::new(move |_: NonNull<NSNotification>| {
        act(&target);
        if let Some(observer) = done.take() {
            // SAFETY: the token this same center handed out.
            unsafe { NSNotificationCenter::defaultCenter().removeObserver((*observer).as_ref()) };
        }
    });
    // SAFETY: without a queue the block runs on the posting thread, which for
    // AppKit's window notifications is the main one.
    let token = unsafe {
        center.addObserverForName_object_queue_usingBlock(
            Some(NSWindowDidExitFullScreenNotification),
            Some(window),
            None,
            &block,
        )
    };
    observer.set(Some(token));
}

/// Brings the window back, from hidden or from the Dock, and focuses it.
pub(crate) fn show(window: &mut Window) {
    let (Some(native), Some(mtm)) = (ns_window(window), MainThreadMarker::new()) else {
        return;
    };
    if native.isMiniaturized() {
        native.deminiaturize(None);
    }
    window.activate_window();
    #[allow(deprecated)]
    NSApplication::sharedApplication(mtm).activateIgnoringOtherApps(true);
    set_shown(true);
    redraw();
}

/// macOS announces through Notification Center only, and closing a window
/// there never means the app is gone, so there is nothing to explain.
pub(crate) fn balloon(_: &str, _: &str) {}
