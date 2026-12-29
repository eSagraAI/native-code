//! Bot desktops in the interface: one shared, live picture of Docker, its image
//! and the containers, plus the pieces the Bot card, Settings, the chat header
//! and the Bots list draw from it.
use crate::theme::*;
use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, Global, Hsla, RenderImage, Role,
    SharedString, Task, div, prelude::*, px,
};
use native_code_core::{
    computer::PreviewFrame,
    desktops::{
        self, BuildState, ContainerState, DesktopService, DesktopTarget, DesktopView, EngineState,
        Overview, Workplace,
    },
};
use std::{
    collections::HashMap,
    sync::Arc,
    time::{Duration, Instant},
};

/// A picture nobody looked at for this long stops being refreshed.
const LOOKING: Duration = Duration::from_secs(4);

pub(crate) struct Desktops {
    service: Option<Arc<DesktopService>>,
    pub(crate) overview: Overview,
    /// What each container (or "image") is doing for the user right now.
    busy: HashMap<String, &'static str>,
    /// The last thing that went wrong, by container name or "image".
    errors: HashMap<String, String>,
    pictures: HashMap<String, Arc<RenderImage>>,
    looked: HashMap<String, Instant>,
    capture: Option<Task<()>>,
    _listen: Option<Task<()>>,
}

struct Shared(Entity<Desktops>);
impl Global for Shared {}

/// The app's one view of the Bot desktops, created on first use.
pub(crate) fn get(cx: &mut App) -> Entity<Desktops> {
    if let Some(shared) = cx.try_global::<Shared>() {
        return shared.0.clone();
    }
    let entity = cx.new(|cx| Desktops::new(desktops::global(), cx));
    cx.set_global(Shared(entity.clone()));
    entity
}

/// Opens a Bot's desktop in the user's browser, to look at it or take over.
pub(crate) fn open(name: String, cx: &mut App) {
    get(cx).update(cx, |desktops, cx| desktops.open(name, cx));
}

impl Desktops {
    fn new(service: Option<Arc<DesktopService>>, cx: &mut Context<Self>) -> Self {
        let listen = service.as_ref().map(|service| {
            let changes = service.subscribe();
            cx.spawn(async move |this, cx| {
                while changes.recv().await.is_ok() {
                    let alive = this.update(cx, |this, cx| {
                        if let Some(service) = &this.service {
                            let overview = service.overview();
                            if overview != this.overview {
                                this.overview = overview;
                                cx.notify();
                            }
                        }
                    });
                    if alive.is_err() {
                        break;
                    }
                }
            })
        });
        Self {
            overview: service
                .as_ref()
                .map(|service| service.overview())
                .unwrap_or_default(),
            service,
            busy: HashMap::new(),
            errors: HashMap::new(),
            pictures: HashMap::new(),
            looked: HashMap::new(),
            capture: None,
            _listen: listen,
        }
    }

    #[cfg(test)]
    pub(crate) fn install_for_test(overview: Overview, cx: &mut App) -> Entity<Self> {
        let entity = cx.new(|cx| {
            let mut desktops = Self::new(None, cx);
            desktops.overview = overview;
            desktops
        });
        cx.set_global(Shared(entity.clone()));
        entity
    }

    pub(crate) fn refresh(&self) {
        if let Some(service) = &self.service {
            service.refresh_now();
        }
    }

    pub(crate) fn busy(&self, key: &str) -> Option<&'static str> {
        self.busy.get(key).copied()
    }

    pub(crate) fn error(&self, key: &str) -> Option<&str> {
        self.errors.get(key).map(String::as_str)
    }

    /// The container a Bot has, or would have, at a Docker place.
    pub(crate) fn container(&self, target: DesktopTarget, bot: &str) -> String {
        match &self.service {
            Some(service) => service.container_name(target, bot),
            None if target == DesktopTarget::Shared => "native-code-shared-vm".into(),
            None => format!("native-code-bot-{bot}"),
        }
    }

    /// The Bot's own desktop when it is up, or the shared one while it has it.
    pub(crate) fn running_for(&self, bot: &str, label: &str) -> Option<&DesktopView> {
        let own = self.container(DesktopTarget::Private, bot);
        self.overview.desktops.iter().find(|desktop| {
            desktop.state.is_up()
                && if desktop.shared {
                    desktop.queue.holder.as_deref() == Some(label)
                } else {
                    desktop.name == own
                }
        })
    }

    fn run(
        &mut self,
        key: String,
        doing: &'static str,
        cx: &mut Context<Self>,
        work: impl FnOnce(&DesktopService) -> Result<Option<String>, String> + Send + 'static,
    ) {
        let Some(service) = self.service.clone() else {
            return;
        };
        if self.busy.contains_key(&key) {
            return;
        }
        self.busy.insert(key.clone(), doing);
        self.errors.remove(&key);
        cx.notify();
        // Docker calls block for seconds to minutes: not on the shared executor.
        let (done, result) = async_channel::bounded(1);
        let started = std::thread::Builder::new()
            .name("nc-desktops-ui".into())
            .spawn(move || {
                let _ = done.send_blocking(work(&service));
            });
        if let Err(error) = started {
            self.busy.remove(&key);
            self.errors.insert(key, error.to_string());
            return;
        }
        cx.spawn(async move |this, cx| {
            let outcome = result
                .recv()
                .await
                .unwrap_or_else(|_| Err("The action stopped unexpectedly.".into()));
            let _ = this.update(cx, |this, cx| {
                this.busy.remove(&key);
                match outcome {
                    Ok(Some(url)) => cx.open_url(&url),
                    Ok(None) => {}
                    Err(error) => {
                        this.errors.insert(key, error);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn start(&mut self, target: DesktopTarget, bot: String, cx: &mut Context<Self>) {
        let name = self.container(target, &bot);
        self.run(name, "Starting…", cx, move |service| {
            service.ensure(target, &bot).map(|_| None)
        });
    }
    pub(crate) fn stop(&mut self, name: String, cx: &mut Context<Self>) {
        self.run(name.clone(), "Stopping…", cx, move |service| {
            service.stop(&name).map(|()| None)
        });
    }
    pub(crate) fn restart(&mut self, name: String, cx: &mut Context<Self>) {
        self.run(name.clone(), "Restarting…", cx, move |service| {
            service.restart(&name).map(|()| None)
        });
    }
    pub(crate) fn remove(&mut self, name: String, cx: &mut Context<Self>) {
        self.pictures.remove(&name);
        self.run(name.clone(), "Removing…", cx, move |service| {
            service.remove(&name).map(|()| None)
        });
    }
    pub(crate) fn open(&mut self, name: String, cx: &mut Context<Self>) {
        self.run(name.clone(), "Opening…", cx, move |service| {
            service.viewer_url(&name).map(Some)
        });
    }
    pub(crate) fn download(&mut self, cx: &mut Context<Self>) {
        self.run("image".into(), "Downloading…", cx, |service| {
            service.build_image(&|_| {}).map(|()| None)
        });
    }
    pub(crate) fn cancel_download(&self) {
        if let Some(service) = &self.service {
            service.cancel_build();
        }
    }
    pub(crate) fn remove_old_images(&mut self, cx: &mut Context<Self>) {
        self.run("old-images".into(), "Cleaning up…", cx, |service| {
            service.remove_old_images().map(|_| None)
        });
    }

    pub(crate) fn picture(&self, name: &str) -> Option<Arc<RenderImage>> {
        self.pictures.get(name).cloned()
    }

    /// Keeps a running desktop's picture fresh while something shows it. Called
    /// from a render; one call lasts a few seconds.
    pub(crate) fn look(&mut self, name: &str, cx: &mut Context<Self>) {
        self.looked.insert(name.to_owned(), Instant::now());
        if self.capture.is_some() || self.service.is_none() {
            return;
        }
        self.capture = Some(cx.spawn(async move |this, cx| {
            loop {
                let Ok(names) = this.update(cx, |this, _| {
                    this.looked.retain(|_, at| at.elapsed() < LOOKING);
                    this.looked.keys().cloned().collect::<Vec<_>>()
                }) else {
                    return;
                };
                if names.is_empty() {
                    let _ = this.update(cx, |this, _| this.capture = None);
                    return;
                }
                for name in names {
                    let Ok(Some(service)) = this.update(cx, |this, _| this.service.clone()) else {
                        return;
                    };
                    let target = name.clone();
                    let picture = cx
                        .background_executor()
                        .spawn(async move { service.thumbnail(&target).ok() })
                        .await;
                    let _ = this.update(cx, |this, cx| this.install(name, picture, cx));
                }
                cx.background_executor()
                    .timer(Duration::from_millis(1500))
                    .await;
            }
        }));
    }

    fn install(&mut self, name: String, frame: Option<PreviewFrame>, cx: &mut Context<Self>) {
        let next = frame.and_then(|frame| picture(frame.width, frame.height, frame.rgba));
        let previous = match next {
            Some(picture) => self.pictures.insert(name, picture),
            None => self.pictures.remove(&name),
        };
        if let Some(previous) = previous {
            cx.drop_image(previous, None);
        }
        cx.notify();
    }
}

/// A captured RGBA frame as GPUI draws it, which is BGRA.
pub(crate) fn picture(width: u32, height: u32, mut pixels: Vec<u8>) -> Option<Arc<RenderImage>> {
    for pixel in pixels.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    let buffer = image::RgbaImage::from_raw(width, height, pixels)?;
    Some(Arc::new(RenderImage::new(vec![image::Frame::new(buffer)])))
}

/// What to say about Docker before any container matters.
pub(crate) fn docker_state(overview: &Overview) -> (&'static str, Hsla) {
    if let BuildState::Building { .. } = overview.build {
        return ("Downloading…", status_warn());
    }
    if !overview.checked {
        return ("Checking…", content(0.45));
    }
    match overview.engine.state {
        EngineState::Ready if overview.image.is_none() => ("Needs download", status_warn()),
        EngineState::Ready => ("Ready", status_ok()),
        EngineState::Unknown => ("Checking…", content(0.45)),
        EngineState::NotInstalled => ("Docker missing", content(0.45)),
        EngineState::NotRunning => ("Docker is off", status_warn()),
        EngineState::NotAnswering => ("Docker is slow", status_warn()),
        EngineState::WindowsContainers | EngineState::Denied => ("Docker problem", status_fail()),
    }
}

pub(crate) fn container_tone(state: ContainerState) -> Hsla {
    match state {
        ContainerState::Running => status_ok(),
        ContainerState::Starting => status_warn(),
        ContainerState::Unhealthy | ContainerState::Other => status_fail(),
        ContainerState::Missing | ContainerState::Stopped => content(0.4),
    }
}

/// The one-line state of a Docker place for a Bot.
pub(crate) fn place_state(
    desktops: &Desktops,
    target: DesktopTarget,
    bot: &str,
) -> (SharedString, Hsla) {
    let name = desktops.container(target, bot);
    if let Some(busy) = desktops.busy(&name) {
        return (busy.into(), status_warn());
    }
    let (docker, tone) = docker_state(&desktops.overview);
    let usable = desktops.overview.engine.state == EngineState::Ready;
    match desktops.overview.find(&name) {
        Some(desktop) if usable && desktop.state.is_up() => {
            let label = match &desktop.queue.holder {
                Some(holder) if desktop.shared => format!("In use by {holder}").into(),
                _ => SharedString::from(desktop.state.label()),
            };
            (label, container_tone(desktop.state))
        }
        Some(desktop) if usable && desktops.overview.image.is_some() => {
            (desktop.state.label().into(), container_tone(desktop.state))
        }
        _ => (docker.into(), tone),
    }
}

pub(crate) fn place_icon(place: Workplace) -> &'static str {
    match place {
        Workplace::Automatic => "sparkles",
        Workplace::Private => "desktop",
        Workplace::Shared => "desktop-shared",
        Workplace::Host => "laptop",
        Workplace::Sandbox => "cloud-upload",
        Workplace::Browser => "globe",
        Workplace::Off => "circle-dashed-hi",
    }
}

/// One choice: icon, name and its state right now. The caller adds the click.
pub(crate) fn tile(
    id: String,
    place: Workplace,
    selected: bool,
    state: Option<(SharedString, Hsla)>,
) -> gpui::Stateful<gpui::Div> {
    choice_tile(id, place.label(), place_icon(place), selected, state)
}

pub(crate) fn choice_tile(
    id: String,
    label: &str,
    glyph: &'static str,
    selected: bool,
    state: Option<(SharedString, Hsla)>,
) -> gpui::Stateful<gpui::Div> {
    let label: SharedString = label.to_owned().into();
    let selector = id.clone();
    let spoken = match &state {
        Some((state, _)) => format!("{label}, {state}"),
        None => label.to_string(),
    };
    div()
        .id(SharedString::from(id))
        .debug_selector(move || selector.clone())
        .role(Role::RadioButton)
        .aria_label(spoken)
        .aria_selected(selected)
        .focusable()
        .tab_stop(true)
        .focus_visible(|s| s.border_color(content(0.8)))
        .cursor_pointer()
        .min_w_0()
        .h(px(76.))
        .px_2()
        .rounded_lg()
        .border_1()
        .border_color(content(if selected { 0.32 } else { 0.07 }))
        .bg(content(if selected { 0.09 } else { 0.02 }))
        .hover(|s| s.bg(content(if selected { 0.11 } else { 0.05 })))
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(3.))
        .child(icon(glyph, 18.).text_color(content(if selected { 0.95 } else { 0.55 })))
        .child(
            div()
                .max_w_full()
                .truncate()
                .text_size(px(12.))
                .line_height(px(16.))
                .text_color(content(if selected { 1. } else { 0.75 }))
                .child(label),
        )
        .child(
            div()
                .h(px(14.))
                .max_w_full()
                .flex()
                .items_center()
                .gap(px(4.))
                .when_some(state, |d, (label, tone)| {
                    d.child(div().size(px(5.)).flex_shrink_0().rounded_full().bg(tone))
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_size(px(10.5))
                                .line_height(px(14.))
                                .text_color(content(0.45))
                                .child(label),
                        )
                }),
        )
}

/// A quiet action button, in the shape of the Bot settings' own.
pub(crate) fn action(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    disabled: bool,
) -> gpui::Stateful<gpui::Div> {
    let id = id.into();
    let selector = id.to_string();
    let label = label.into();
    div()
        .id(id)
        .debug_selector(move || selector.clone())
        .role(Role::Button)
        .aria_label(label.clone())
        .focusable()
        .tab_stop(!disabled)
        .focus_visible(|s| s.border_color(content(0.8)))
        .flex_shrink_0()
        .px_2p5()
        .py_1()
        .rounded_md()
        .border_1()
        .border_color(content(0.08))
        .text_size(px(12.))
        .text_color(content(0.8))
        .when(disabled, |d| d.opacity(0.4))
        .when(!disabled, |d| {
            d.cursor_pointer().hover(|s| s.bg(content(0.06)))
        })
        .child(label)
}

/// The live screen, or a calm placeholder of the same size.
pub(crate) fn screen(picture: Option<Arc<RenderImage>>, waiting: &'static str) -> AnyElement {
    div()
        .w_full()
        .h(px(190.))
        .rounded_lg()
        .overflow_hidden()
        .border_1()
        .border_color(content(0.06))
        .bg(background_base())
        .flex()
        .items_center()
        .justify_center()
        .map(|d| match picture {
            Some(picture) => d.child(
                gpui::img(gpui::ImageSource::Render(picture))
                    .size_full()
                    .object_fit(gpui::ObjectFit::Contain),
            ),
            None => d.child(
                div()
                    .text_size(px(12.))
                    .text_color(content(0.4))
                    .child(waiting),
            ),
        })
        .into_any_element()
}
