//! The tray icon on Linux: a StatusNotifierItem on the session bus, drawn by
//! KDE, Cinnamon, XFCE, sway bars and GNOME with the AppIndicator extension.
//!
//! All D-Bus traffic happens on the icon's own threads. A desktop without a
//! tray never shows the icon, so the window only hides while [`available`] and
//! comes back by itself if the tray goes away.
use super::{Command, Model, set_shown, store_model};
use crate::platform::x11;
use gpui::Window;
use ksni::{
    Icon, OfflineReason, ToolTip, Tray,
    blocking::TrayMethods,
    menu::{MenuItem, StandardItem},
};
use std::{
    cell::{Cell, RefCell},
    sync::{
        atomic::{AtomicU8, Ordering},
        mpsc,
    },
};

const STARTING: u8 = 0;
const ONLINE: u8 = 1;
const OFFLINE: u8 = 2;
static STATE: AtomicU8 = AtomicU8::new(STARTING);

thread_local! {
    /// Dropping the sender takes the icon down.
    static ICON: RefCell<Option<mpsc::Sender<Model>>> = const { RefCell::new(None) };
    static HIDDEN: Cell<bool> = const { Cell::new(false) };
}

struct Item {
    model: Model,
    icons: Vec<Icon>,
    commands: async_channel::Sender<Command>,
}

impl Item {
    fn send(&self, command: Command) {
        let _ = self.commands.try_send(command);
    }

    fn toggle(&self) -> Command {
        if self.model.shown {
            Command::Hide
        } else {
            Command::Show
        }
    }

    fn entry(&self, label: String, command: Command) -> MenuItem<Self> {
        StandardItem {
            // An underscore marks an access key in this protocol.
            label: label.replace('_', "__"),
            activate: Box::new(move |item: &mut Self| item.send(command.clone())),
            ..Default::default()
        }
        .into()
    }
}

impl Tray for Item {
    fn id(&self) -> String {
        "ai.esagra.nativecode".into()
    }

    fn title(&self) -> String {
        "Native Code".into()
    }

    fn icon_pixmap(&self) -> Vec<Icon> {
        self.icons.clone()
    }

    fn tool_tip(&self) -> ToolTip {
        ToolTip {
            title: self.model.tooltip(),
            ..Default::default()
        }
    }

    fn activate(&mut self, _x: i32, _y: i32) {
        self.send(self.toggle());
    }

    fn menu(&self) -> Vec<MenuItem<Self>> {
        let toggle = if self.model.shown {
            "Hide to tray"
        } else {
            "Show Native Code"
        };
        let mut menu = vec![self.entry(toggle.into(), self.toggle())];
        if !self.model.threads.is_empty() {
            menu.push(MenuItem::Separator);
            menu.extend(
                self.model
                    .threads
                    .iter()
                    .map(|(id, title)| self.entry(title.clone(), Command::Session(*id))),
            );
        }
        if !self.model.bots.is_empty() {
            menu.push(MenuItem::Separator);
            menu.extend(
                self.model
                    .bots
                    .iter()
                    .map(|(id, label)| self.entry(label.clone(), Command::Bot(id.clone()))),
            );
        }
        menu.push(MenuItem::Separator);
        menu.push(self.entry("Quit Native Code".into(), Command::Quit));
        menu
    }

    fn watcher_online(&self) {
        STATE.store(ONLINE, Ordering::SeqCst);
    }

    fn watcher_offline(&self, _reason: OfflineReason) -> bool {
        // A window hidden behind an icon that is gone would be unreachable.
        if STATE.swap(OFFLINE, Ordering::SeqCst) == ONLINE && !self.model.shown {
            self.send(Command::Show);
        }
        true
    }
}

/// The app's logo at the sizes trays draw, as the ARGB32 the protocol wants.
fn icons() -> Vec<Icon> {
    let logo = include_bytes!("../../assets/native-code.png");
    let Ok(logo) = image::load_from_memory(logo) else {
        return Vec::new();
    };
    [24, 48]
        .into_iter()
        .map(|side| {
            let mut data = logo
                .resize_exact(side, side, image::imageops::FilterType::Lanczos3)
                .to_rgba8()
                .into_raw();
            for pixel in data.as_chunks_mut::<4>().0 {
                pixel.rotate_right(1);
            }
            Icon {
                width: side as i32,
                height: side as i32,
                data,
            }
        })
        .collect()
}

pub(crate) fn start() -> Option<async_channel::Receiver<Command>> {
    let (commands, receiver) = async_channel::unbounded();
    let (models, updates) = mpsc::channel::<Model>();
    let model = super::model();
    STATE.store(STARTING, Ordering::SeqCst);
    std::thread::Builder::new()
        .name("tray".into())
        .spawn(move || {
            let item = Item {
                model,
                icons: icons(),
                commands,
            };
            let handle = match item.assume_sni_available(true).spawn() {
                Ok(handle) => handle,
                Err(error) => {
                    STATE.store(OFFLINE, Ordering::SeqCst);
                    log::info!("This desktop has no tray: {error}");
                    return;
                }
            };
            let _ = STATE.compare_exchange(STARTING, ONLINE, Ordering::SeqCst, Ordering::SeqCst);
            while let Ok(model) = updates.recv() {
                handle.update(|item| item.model = model);
            }
            handle.shutdown().wait();
        })
        .ok()?;
    ICON.with(|icon| *icon.borrow_mut() = Some(models));
    Some(receiver)
}

pub(crate) fn remove() {
    ICON.with(|icon| icon.borrow_mut().take());
    STATE.store(OFFLINE, Ordering::SeqCst);
}

/// Whether the desktop is showing the icon right now.
pub(crate) fn available() -> bool {
    STATE.load(Ordering::SeqCst) == ONLINE
}

pub(crate) fn update(model: Model) {
    if super::model() == model {
        return;
    }
    store_model(model);
    publish();
}

fn publish() {
    ICON.with(|icon| {
        if let Some(icon) = icon.borrow().as_ref() {
            let _ = icon.send(super::model());
        }
    });
}

fn mark(shown: bool) {
    HIDDEN.with(|hidden| hidden.set(!shown));
    set_shown(shown);
    publish();
}

pub(crate) fn balloon(title: &str, body: &str) {
    let (title, body) = (title.to_owned(), body.to_owned());
    std::thread::spawn(move || {
        if let Err(error) = notify_rust::Notification::new()
            .appname("Native Code")
            .summary(&title)
            .body(&body)
            .show()
        {
            log::warn!("Tray notice not shown: {error}");
        }
    });
}

pub(crate) fn visible(window: &Window) -> bool {
    // On Wayland the window is minimized, and the desktop can bring it back
    // without asking the app.
    if HIDDEN.with(Cell::get) && window.is_window_active() {
        HIDDEN.with(|hidden| hidden.set(false));
    }
    !HIDDEN.with(Cell::get)
}

/// Hides the window: withdrawn on X11, minimized on Wayland, whose protocol has
/// no way to hide a window and keep it.
pub(crate) fn hide(window: &Window) {
    match x11::id(window) {
        Some(id) => {
            if let Err(error) = x11::set_mapped(id, false) {
                log::warn!("The window could not be hidden: {error}");
                window.minimize_window();
            }
        }
        None => window.minimize_window(),
    }
    mark(false);
}

pub(crate) fn show(window: &mut Window) {
    if let Some(id) = x11::id(window)
        && let Err(error) = x11::set_mapped(id, true)
    {
        log::warn!("The window could not be shown again: {error}");
    }
    window.activate_window();
    mark(true);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(model: Model) -> (Item, async_channel::Receiver<Command>) {
        let (commands, receiver) = async_channel::unbounded();
        (
            Item {
                model,
                icons: Vec::new(),
                commands,
            },
            receiver,
        )
    }

    fn labels(item: &Item) -> Vec<String> {
        item.menu()
            .iter()
            .map(|entry| match entry {
                MenuItem::Standard(entry) => entry.label.clone(),
                _ => "—".into(),
            })
            .collect()
    }

    #[test]
    fn the_menu_lists_work_and_its_clicks_reach_the_shell() {
        let (mut item, commands) = item(Model {
            shown: true,
            threads: vec![(7, "Fix snake_case".into())],
            bots: vec![("ghost".into(), "Ghost".into())],
        });
        assert_eq!(
            labels(&item),
            [
                "Hide to tray",
                "—",
                "Fix snake__case",
                "—",
                "Ghost",
                "—",
                "Quit Native Code"
            ]
        );
        for entry in item.menu() {
            if let MenuItem::Standard(entry) = entry {
                (entry.activate)(&mut item);
            }
        }
        let sent: Vec<_> = std::iter::from_fn(|| commands.try_recv().ok()).collect();
        assert_eq!(
            sent,
            [
                Command::Hide,
                Command::Session(7),
                Command::Bot("ghost".into()),
                Command::Quit
            ]
        );
    }

    #[test]
    fn losing_the_tray_brings_a_hidden_window_back() {
        let (hidden, commands) = item(Model::default());
        STATE.store(ONLINE, Ordering::SeqCst);
        assert!(hidden.watcher_offline(OfflineReason::No));
        assert!(!available());
        assert_eq!(commands.try_recv(), Ok(Command::Show));
        // It was already gone: nothing left to bring back.
        assert!(hidden.watcher_offline(OfflineReason::No));
        assert!(commands.try_recv().is_err());
    }

    #[test]
    fn the_logo_is_opaque_argb_at_tray_sizes() {
        let icons = icons();
        assert_eq!(icons.len(), 2);
        for icon in icons {
            assert_eq!(icon.data.len() as i32, icon.width * icon.height * 4);
            let middle = ((icon.height / 2 * icon.width + icon.width / 2) * 4) as usize;
            assert_eq!(icon.data[middle], 255);
        }
    }
}
