//! Notifications on Linux, over the desktop's `org.freedesktop.Notifications`
//! service. Every call to the session bus runs on a thread of its own, so a
//! slow or missing service never holds the UI.
use super::{Notification, Permission, Target, resolved};
use crate::notifications::delivery::NotificationGate;
use notify_rust::Hint;
use std::{
    cell::RefCell,
    collections::VecDeque,
    sync::{
        Mutex, OnceLock,
        mpsc::{self, Receiver},
    },
};

const APP_NAME: &str = "Native Code";
/// The name of the installed `.desktop` file, which gives the app its icon.
const DESKTOP_ENTRY: &str = "ai.esagra.nativecode";

static CLICKS: Mutex<VecDeque<Target>> = Mutex::new(VecDeque::new());
/// Whether the last look at the session bus found a notification service.
static SERVICE: OnceLock<bool> = OnceLock::new();

thread_local! {
    static GATE: RefCell<NotificationGate> = RefCell::new(NotificationGate::default());
}

pub fn initialize(app: &gpui::App) -> bool {
    app.set_app_identity(DESKTOP_ENTRY, APP_NAME);
    true
}

/// Linux has no per-app permission to ask for: notifications work when the
/// desktop runs a notification service, which starts on demand.
pub fn permission() -> Receiver<Permission> {
    let answer = |found: bool| {
        if found {
            Permission::Granted
        } else {
            Permission::Unsupported
        }
    };
    if let Some(found) = SERVICE.get() {
        return resolved(answer(*found));
    }
    let (sender, receiver) = mpsc::channel();
    std::thread::spawn(move || {
        let found = notify_rust::get_server_information().is_ok();
        let _ = sender.send(answer(*SERVICE.get_or_init(|| found)));
    });
    receiver
}

pub fn request_permission() -> Receiver<Permission> {
    permission()
}

fn build(notification: &Notification) -> notify_rust::Notification {
    let title = notification.subtitle.trim();
    let mut built = notify_rust::Notification::new();
    built
        .appname(APP_NAME)
        .summary(if title.is_empty() { APP_NAME } else { title })
        // Desktops read the body as markup.
        .body(&escape(&notification.body))
        .action("default", "Open")
        .hint(Hint::DesktopEntry(DESKTOP_ENTRY.into()))
        // The app plays its own cue when the user wants one.
        .hint(Hint::SuppressSound(true));
    if let Some(image) = notification.image.as_deref().and_then(|path| path.to_str()) {
        built.image_path(image);
    }
    built
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

pub fn show(_: &gpui::App, notification: Notification) -> Receiver<Result<(), String>> {
    let target = Target::from_tag(&notification.tag);
    let key = match target {
        Some(target) => format!("{}|{}", target.key(), notification.body),
        None => format!("{}|{}", notification.tag, notification.body),
    };
    let now = native_code_core::time::now_ms();
    if !GATE.with(|gate| gate.borrow_mut().allow(&key, now)) {
        return resolved(Ok(()));
    }
    let sound = notification.sound;
    let built = build(&notification);
    let (sender, receiver) = mpsc::channel();
    std::thread::spawn(move || match built.show() {
        Ok(handle) => {
            let _ = sender.send(Ok(()));
            if sound {
                crate::sound::play(crate::sound::Cue::Finished);
            }
            // Blocks until the notification closes or is clicked.
            handle.wait_for_action(|action| {
                if action == "default"
                    && let Some(target) = target
                    && let Ok(mut clicks) = CLICKS.lock()
                {
                    clicks.push_back(target);
                }
            });
        }
        Err(error) => {
            let _ = sender.send(Err(format!(
                "This desktop could not show the notification: {error}"
            )));
        }
    });
    receiver
}

pub fn drain_clicks() -> Vec<Target> {
    CLICKS
        .lock()
        .map(|mut clicks| clicks.drain(..).collect())
        .unwrap_or_default()
}

pub fn set_dock_badge(_: usize) {}

/// The protocol closes a notification only from its live handle, which waits
/// for the click; an old one leaves by itself.
pub fn dismiss(_: &gpui::App, _: &str) {}

/// Each desktop has its own settings app.
pub fn open_settings() -> Result<(), String> {
    let desktop = std::env::var("XDG_CURRENT_DESKTOP")
        .unwrap_or_default()
        .to_lowercase();
    let (program, argument) = settings_command(&desktop)
        .ok_or("Open your desktop's settings to change its notifications.")?;
    let mut command = std::process::Command::new(program);
    command
        .arg(argument)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    let mut child = command
        .spawn()
        .map_err(|error| format!("{program} could not be opened: {error}"))?;
    std::thread::spawn(move || child.wait());
    Ok(())
}

fn settings_command(desktop: &str) -> Option<(&'static str, &'static str)> {
    [
        ("kde", ("systemsettings", "kcm_notifications")),
        ("cinnamon", ("cinnamon-settings", "notifications")),
        ("gnome", ("gnome-control-center", "notifications")),
        ("unity", ("gnome-control-center", "notifications")),
        ("xfce", ("xfce4-notifyd-config", "--socket-id=0")),
    ]
    .into_iter()
    .find(|(name, _)| desktop.contains(name))
    .map(|(_, command)| command)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_notification_names_the_app_and_escapes_its_markup() {
        let built = build(&Notification {
            tag: "native-code-session:42:1".into(),
            subtitle: " Review PR ".into(),
            body: "Vec<String> & more".into(),
            image: Some("/tmp/avatar.png".into()),
            sound: false,
        });
        assert_eq!(built.appname, "Native Code");
        assert_eq!(built.summary, "Review PR");
        assert_eq!(built.body, "Vec&lt;String&gt; &amp; more");
        assert!(
            built
                .hints
                .contains(&Hint::DesktopEntry("ai.esagra.nativecode".into()))
        );
        assert!(
            built
                .hints
                .contains(&Hint::ImagePath("/tmp/avatar.png".into()))
        );
    }

    #[test]
    fn settings_open_on_the_desktops_that_have_them() {
        assert_eq!(
            settings_command("ubuntu:gnome").unwrap().0,
            "gnome-control-center"
        );
        assert_eq!(settings_command("kde").unwrap().0, "systemsettings");
        assert!(settings_command("sway").is_none());
    }
}
