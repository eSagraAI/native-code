use gpui::{AnyElement, Div, Hsla, Role, Stateful, Svg, div, img, prelude::*, px, rgb, rgba, svg};
// Shared appearance tokens. Interaction fills use translucent content ink
// rather than opaque replacement greys. The default theme is strictly
// monochrome — deep black, greys, white — and every accent-derived light
// resolves through `accent_is_neutral`; opt-in color palettes keep their
// chromatic voice.
pub(crate) const CHAT: u32 = 0x141414;
pub(crate) const TEXT: u32 = 0xebebeb;
/// Native Code brand azure, kept for the terminal's OSC color reply; the
/// default theme's accent is neutral white (dark) / ink (light).
pub(crate) const ACCENT: u32 = 0x4da3f5;
/// Native Code brand cyan and deep azure, for the atmosphere washes and
/// luminous edges around the selected accent.
pub(crate) const BRAND_CYAN: u32 = 0x38bdf8;
pub(crate) const BRAND_AZURE: u32 = 0x3b82f6;
pub(crate) const COLUMN: f32 = 832.;
/// The transcript's side padding inside `COLUMN`: the docked composer's
/// 10px inset, 1px border and 12px text padding, so prose lines up with the
/// composer's text as it scrolls past.
pub(crate) const COLUMN_PAD: f32 = 23.;
pub(crate) const TITLE_BAR_HEIGHT: f32 = 40.;
pub(crate) const TITLE_TAB_TEXT_SIZE: f32 = 13.;
pub(crate) const TITLE_TAB_MAX_WIDTH: f32 = 224.;
pub(crate) const PANE_HEADER_HEIGHT: f32 = 36.;
/// Every tab's plate: title, file and terminal tabs, and the new-tab button.
pub(crate) const TAB_PLATE_HEIGHT: f32 = 27.;

/// Attachment previews keep a fixed crop, independent of image dimensions.
pub(crate) fn attachment_thumbnail(source: impl Into<gpui::ImageSource>) -> gpui::AnyElement {
    div()
        .size(px(36.))
        .min_w(px(36.))
        .min_h(px(36.))
        .max_w(px(36.))
        .max_h(px(36.))
        .flex_shrink_0()
        .rounded_lg()
        .overflow_hidden()
        .child(
            img(source)
                .size(px(36.))
                .aspect_square()
                .flex_shrink_0()
                .rounded_lg()
                .object_fit(gpui::ObjectFit::Cover),
        )
        .into_any_element()
}

#[derive(Clone, Copy, PartialEq)]
struct Tokens {
    light: bool,
    ink: Hsla,
    accent: Hsla,
    user_accent: Option<Hsla>,
    shell: Hsla,
    pane: Hsla,
    inset_pane: Hsla,
    syntax: [u32; 11],
    diff: [u32; 4],
    diff_strong: bool,
}
thread_local! {
    /// What views paint with: the target, or a step of the tween toward it.
    static TOKENS: std::cell::RefCell<Option<Tokens>> = const { std::cell::RefCell::new(None) };
    static TARGET: std::cell::RefCell<Option<Tokens>> = const { std::cell::RefCell::new(None) };
    static TWEEN: std::cell::Cell<Option<(Tokens, std::time::Instant)>> = const { std::cell::Cell::new(None) };
}
/// Switching to a project with other colors blends into them over this long.
const TWEEN_LENGTH: std::time::Duration = std::time::Duration::from_millis(360);

#[cfg(test)]
pub(crate) fn configure(p: &crate::settings::Preferences, system_light: bool) -> bool {
    configure_project(p, None, system_light, false)
}

/// Test helper: save the painted tokens and restore them on drop, so a test
/// can configure themes without leaking into its neighbours.
#[cfg(test)]
pub(crate) fn configure_for_test() -> impl Drop {
    struct Restore(Option<Tokens>);
    impl Drop for Restore {
        fn drop(&mut self) {
            TOKENS.with(|tokens| *tokens.borrow_mut() = self.0);
            TARGET.with(|target| *target.borrow_mut() = None);
            TWEEN.set(None);
        }
    }
    Restore(TOKENS.with(|tokens| *tokens.borrow()))
}
/// Paint with `project`'s colors in place of the app-wide ones. With
/// `animate`, a change of colors blends from what is on screen; call again
/// each frame while [`tweening`] so the blend advances. Returns whether the
/// painted colors changed.
pub(crate) fn configure_project(
    p: &crate::settings::Preferences,
    project: Option<&native_code_core::project_appearance::ProjectTheme>,
    system_light: bool,
    animate: bool,
) -> bool {
    let light = p.theme == "light" || (p.theme == "system" && system_light);
    let (workspace_theme, accent_color, hue, saturation, dark_lightness) = match project {
        Some(t) => (
            t.workspace_theme.as_str(),
            t.accent_color.as_deref(),
            t.hue,
            t.saturation,
            t.dark_lightness,
        ),
        None => (
            p.workspace_theme.as_str(),
            p.accent_color.as_deref(),
            p.theme_hue,
            p.theme_saturation,
            p.theme_dark_lightness,
        ),
    };
    let palette = crate::settings::palette(workspace_theme, light);
    let glass = window_glass(p, system_light);
    // Both layouts derive their surface roles from the same saved settings.
    let shell = gpui::hsla(
        hue.min(360) as f32 / 360.,
        saturation.min(100) as f32 / 100.,
        if light {
            0.97
        } else {
            dark_lightness.min(30) as f32 / 100.
        },
        if glass {
            p.sidebar_opacity.clamp(15, 100) as f32 / 100.
        } else {
            1.
        },
    );
    let mut pane = shell;
    pane.a = if glass && p.body_glass { 0.28 } else { 1. };
    // The window already paints its glass tint. A glass content card reveals
    // that layer directly; adding another tint would hide the desktop twice.
    // Solid content keeps its deeper dark tone or white light appearance.
    let mut inset_pane = shell;
    inset_pane.l = if light { 1. } else { shell.l * 0.45 };
    inset_pane.a = if glass && p.body_glass { 0. } else { 1. };
    let custom = accent_color
        .filter(|s| s.len() == 7)
        .and_then(|s| u32::from_str_radix(s.trim_start_matches('#'), 16).ok());
    let tokens = Tokens {
        light,
        ink: rgb(palette.content).into(),
        accent: rgb(custom.unwrap_or(palette.accent)).into(),
        user_accent: custom.map(|c| rgb(c).into()),
        shell,
        pane,
        inset_pane,
        diff: diff_palette(&p.diff_palette, light),
        diff_strong: p.diff_palette == "high-contrast",
        syntax: syntax_palette(workspace_theme, light),
    };
    let now = std::time::Instant::now();
    if TARGET.with(|t| t.replace(Some(tokens))) != Some(tokens) {
        let shown = TOKENS.with(|t| *t.borrow());
        // A light/dark flip repaints too much at once to blend well.
        TWEEN.set(
            shown
                .filter(|shown| animate && shown.light == light)
                .map(|shown| (shown, now)),
        );
    }
    let painted = match TWEEN.get() {
        Some((from, start)) => {
            let t = (now - start).as_secs_f32() / TWEEN_LENGTH.as_secs_f32();
            if t >= 1. {
                TWEEN.set(None);
                tokens
            } else {
                // Ease out: quick to respond, gentle to settle.
                from.mix(&tokens, 1. - (1. - t).powi(3))
            }
        }
        None => tokens,
    };
    TOKENS.with(|current| current.replace(Some(painted)) != Some(painted))
}
/// Whether colors are still blending toward a project's theme.
pub(crate) fn tweening() -> bool {
    TWEEN.get().is_some()
}
impl Tokens {
    fn mix(&self, to: &Self, t: f32) -> Self {
        let color = |a: Hsla, b: Hsla| -> Hsla {
            let (a, b) = (a.to_rgb(), b.to_rgb());
            gpui::Rgba {
                r: a.r + (b.r - a.r) * t,
                g: a.g + (b.g - a.g) * t,
                b: a.b + (b.b - a.b) * t,
                a: a.a + (b.a - a.a) * t,
            }
            .into()
        };
        let hex = |a: u32, b: u32| -> u32 {
            [16, 8, 0].iter().fold(0, |out, shift| {
                let (a, b) = (((a >> shift) & 0xff) as f32, ((b >> shift) & 0xff) as f32);
                out | (((a + (b - a) * t).round() as u32) << shift)
            })
        };
        Self {
            ink: color(self.ink, to.ink),
            accent: color(self.accent, to.accent),
            // Going to or from the theme's own accent blends through it.
            user_accent: match (self.user_accent, to.user_accent) {
                (None, None) => None,
                (from, to_accent) => Some(color(
                    from.unwrap_or(self.accent),
                    to_accent.unwrap_or(to.accent),
                )),
            },
            shell: color(self.shell, to.shell),
            pane: color(self.pane, to.pane),
            inset_pane: color(self.inset_pane, to.inset_pane),
            syntax: std::array::from_fn(|i| hex(self.syntax[i], to.syntax[i])),
            diff: std::array::from_fn(|i| hex(self.diff[i], to.diff[i])),
            ..*to
        }
    }
}

/// Platforms whose compositor blurs the desktop behind the window: macOS
/// vibrancy and Windows Acrylic. Linux blur is compositor-dependent, so it
/// stays opaque rather than exposing the raw desktop.
pub(crate) const GLASS_PLATFORM: bool = cfg!(any(target_os = "macos", target_os = "windows"));
pub(crate) fn window_glass(p: &crate::settings::Preferences, system_light: bool) -> bool {
    GLASS_PLATFORM && p.theme != "light" && !(p.theme == "system" && system_light)
}
/// What the compositor puts behind a window that does or doesn't paint glass.
pub(crate) fn window_backdrop(glass: bool) -> gpui::WindowBackgroundAppearance {
    if glass && GLASS_PLATFORM {
        gpui::WindowBackgroundAppearance::Blurred
    } else {
        gpui::WindowBackgroundAppearance::Opaque
    }
}
pub(crate) fn accent_color() -> Hsla {
    TOKENS.with(|t| {
        t.borrow()
            .as_ref()
            .map(|t| t.accent)
            // Before preferences load the default theme is monochrome, so
            // the fallback is neutral white rather than the brand azure
            // (which lives on as ACCENT for the terminal's OSC reply).
            .unwrap_or_else(|| white(1.))
    })
}
pub(crate) fn content(alpha: f32) -> Hsla {
    let mut color: Hsla = TOKENS.with(|t| {
        t.borrow()
            .as_ref()
            .map(|t| t.ink)
            .unwrap_or_else(|| rgb(TEXT).into())
    });
    color.a = alpha;
    color
}

/// Semantic status colors, tuned per theme: light themes use the darker
/// 600-shade so text and dots keep contrast on light surfaces.
pub(crate) fn status_ok() -> Hsla {
    rgb(if is_light() { 0x059669 } else { 0x34d399 }).into()
}
pub(crate) fn status_warn() -> Hsla {
    rgb(if is_light() { 0xd97706 } else { 0xfbbf24 }).into()
}
pub(crate) fn status_fail() -> Hsla {
    rgb(if is_light() { 0xdc2626 } else { 0xf87171 }).into()
}

/// `[data-composer-box]::before` uses content ink at 3% over its backdrop.
/// Light mode instead gives the box the solid `background-base` surface.
pub(crate) fn composer_fill() -> Hsla {
    let light = TOKENS.with(|tokens| tokens.borrow().as_ref().is_some_and(|t| t.light));
    if light {
        let mut background = shell_fill();
        background.a = 1.;
        background
    } else {
        content(0.03)
    }
}

/// The inset composer's frost; the solid light surface has no backdrop blur.
pub(crate) fn composer_blur() -> f32 {
    let light = TOKENS.with(|tokens| tokens.borrow().as_ref().is_some_and(|t| t.light));
    if light { 0. } else { 24. }
}

/// The accent picked in Settings; `None` keeps the theme's neutral ink.
fn user_accent() -> Option<Hsla> {
    TOKENS.with(|t| t.borrow().as_ref().and_then(|t| t.user_accent))
}
/// `var(--user-accent-color, var(--color-accent))`.
pub(crate) fn picked_accent() -> Hsla {
    user_accent().unwrap_or_else(accent_color)
}
/// Whether the active accent carries no hue: the default theme is strictly
/// monochrome, so every accent-derived light resolves to neutral white (dark)
/// or ink (light) instead of a brand colour. Opt-in color palettes and custom
/// accents keep their chromatic voice.
pub(crate) fn accent_is_neutral() -> bool {
    picked_accent().s <= 0.02
}
/// A decorative chrome color: `neutral` in the strictly monochrome default
/// theme, `chromatic` while an opt-in color palette or custom accent is
/// active. Hardcoded decorative hues use this so color themes keep their
/// voice while the default stays free of chroma.
pub(crate) fn chrome(neutral: Hsla, chromatic: Hsla) -> Hsla {
    if accent_is_neutral() {
        neutral
    } else {
        chromatic
    }
}
/// Mix the active accent toward a brand colour, keeping the requested alpha.
/// Themes with another accent carry their own hue into the atmosphere while
/// retaining the cyan/azure light of Native Code. A neutral accent paints
/// neutral light instead: white washes in dark, ink washes in light.
fn brand_mix(brand: u32, weight: f32, alpha: f32) -> Hsla {
    let picked = picked_accent();
    if picked.s <= 0.02 {
        return if is_light() {
            black(alpha)
        } else {
            white(alpha)
        };
    }
    let accent = picked.to_rgb();
    let brand: Hsla = rgb(brand).into();
    let brand = brand.to_rgb();
    let mix = |a: f32, b: f32| a + (b - a) * weight;
    gpui::Rgba {
        r: mix(accent.r, brand.r),
        g: mix(accent.g, brand.g),
        b: mix(accent.b, brand.b),
        a: alpha,
    }
    .into()
}
/// Cyan light of the brand atmosphere, tinted by the active accent.
pub(crate) fn brand_cyan(alpha: f32) -> Hsla {
    brand_mix(BRAND_CYAN, 0.6, alpha)
}
/// Deep azure of the brand atmosphere, tinted by the active accent.
pub(crate) fn brand_azure(alpha: f32) -> Hsla {
    brand_mix(BRAND_AZURE, 0.5, alpha)
}
/// The outer glow of an active or focused interactive surface.
pub(crate) fn brand_glow(alpha: f32) -> Hsla {
    brand_cyan(alpha * if is_light() { 0.7 } else { 1. })
}

/// The chat canvas atmosphere behind the whole conversation. The monochrome
/// default paints a neutral graphite gradient — same luminance structure as
/// the olive voice, zero chroma — while opt-in color palettes keep the warm
/// olive atmosphere (paper in light themes). A custom project background
/// keeps leading and only the air (glows and lattice) is painted over it.
///
/// Each tone desaturates in place: the neutral variant keeps the exact
/// lightness and alpha of its chromatic counterpart, so the atmosphere's
/// luminance design is identical in both voices.
fn canvas_tone(hue: f32, saturation: f32, lightness: f32, alpha: f32) -> Hsla {
    if accent_is_neutral() {
        gpui::hsla(0., 0., lightness, alpha)
    } else {
        gpui::hsla(hue, saturation, lightness, alpha)
    }
}
pub(crate) fn chat_canvas_base_top() -> Hsla {
    if is_light() {
        canvas_tone(80. / 360., 0.24, 0.955, 0.96)
    } else {
        canvas_tone(84. / 360., 0.2, 0.105, 0.94)
    }
}
#[cfg(test)]
pub(crate) fn chat_canvas_base_bottom() -> Hsla {
    if is_light() {
        canvas_tone(88. / 360., 0.2, 0.905, 0.96)
    } else {
        canvas_tone(92. / 360., 0.24, 0.062, 0.94)
    }
}
/// Light entering from the top-left corner.
pub(crate) fn chat_canvas_glow() -> Hsla {
    if is_light() {
        canvas_tone(78. / 360., 0.34, 0.72, 0.16)
    } else {
        canvas_tone(80. / 360., 0.32, 0.52, 0.1)
    }
}
/// Depth settling in the lower right corner.
pub(crate) fn chat_canvas_depth() -> Hsla {
    if is_light() {
        canvas_tone(96. / 360., 0.26, 0.78, 0.14)
    } else {
        canvas_tone(100. / 360., 0.36, 0.19, 0.16)
    }
}
/// The discrete dot lattice's ink: quiet texture, never competing with prose.
pub(crate) fn chat_canvas_dot() -> Hsla {
    if is_light() {
        canvas_tone(84. / 360., 0.3, 0.32, 0.05)
    } else {
        canvas_tone(80. / 360., 0.3, 0.75, 0.035)
    }
}
/// Accent ink for small labels. Light themes darken the accent so it clears
/// AA on pale washes and paper.
pub(crate) fn accent_text() -> Hsla {
    let accent = picked_accent();
    if is_light() {
        let c = accent.to_rgb();
        gpui::Rgba {
            r: c.r * 0.82,
            g: c.g * 0.82,
            b: c.b * 0.82,
            a: 1.,
        }
        .into()
    } else {
        accent
    }
}
/// `.user-message-bubble`: the picked accent as a near-solid surface, like
/// the reference capture's blue bubble, in both themes and with custom
/// accents. The ink on top is chosen by [`user_bubble_ink`].
pub(crate) fn user_bubble_fill() -> Hsla {
    picked_accent().opacity(if is_light() { 0.9 } else { 0.95 })
}
/// `var(--bot-color)` as a solid bubble surface: the Bot's identity colour
/// darkened until white ink clears AA, whichever palette colour the Bot
/// picked. A Mono chat signs its user turns with this instead of the theme
/// accent, leaving coloured bubbles to the conversation's protagonist.
pub(crate) fn identity_bubble_fill(color: u32) -> Hsla {
    let c = rgb(color);
    let linear = |v: f32| {
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    let luminance =
        |r: f32, g: f32, b: f32| 0.2126 * linear(r) + 0.7152 * linear(g) + 0.0722 * linear(b);
    // White ink clears 4.5:1 against surfaces under ~0.183 luminance.
    let mut scale = 1.0f32;
    while luminance(c.r * scale, c.g * scale, c.b * scale) > 0.165 && scale > 0.25 {
        scale -= 0.01;
    }
    gpui::Rgba {
        r: c.r * scale,
        g: c.g * scale,
        b: c.b * scale,
        a: 1.,
    }
    .into()
}
/// The ink on [`identity_bubble_fill`]: always white, AA by construction.
pub(crate) fn identity_bubble_ink() -> Hsla {
    white(1.)
}
/// The ink on the solid user bubble: black or white by the accent's relative
/// luminance, the same AA rule `primary_action` uses for the send button.
pub(crate) fn user_bubble_ink() -> Hsla {
    primary_action(true).1
}
/// A file chip on the solid user bubble: a frosted lift of the bubble's ink,
/// so the chip reads as part of the bubble instead of a grey dump.
pub(crate) fn bubble_chip_fill() -> Hsla {
    user_bubble_ink().opacity(0.14)
}
/// The assistant reply card's surface: graphite `#1b1b1e` over the flat
/// dark chat canvas, a white card over the warm paper in light ones.
pub(crate) fn assistant_card_fill() -> Hsla {
    if is_light() {
        white(0.86)
    } else {
        rgb(0x1b1b1c).into()
    }
}
/// `.user-message-bubble[data-draft]`: an 8% wash inside a 38% dashed edge.
pub(crate) fn draft_bubble_fill() -> Hsla {
    user_accent().map_or_else(
        || brand_cyan(if is_light() { 0.06 } else { 0.08 }),
        |a| a.opacity(0.08),
    )
}
pub(crate) fn draft_bubble_edge() -> Hsla {
    user_accent().map_or_else(
        || brand_cyan(if is_light() { 0.34 } else { 0.42 }),
        |a| a.opacity(0.38),
    )
}
/// `.primary-action`: the active accent with black or white ink chosen by
/// relative luminance, so the brand blue stays AA in both themes.
pub(crate) fn primary_action(enabled: bool) -> (Hsla, Hsla) {
    let accent = picked_accent();
    if !enabled {
        return (accent.opacity(0.28), content(0.35));
    }
    let rgba = accent.to_rgb();
    let linear = |v: f32| {
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    let luminance = 0.2126 * linear(rgba.r) + 0.7152 * linear(rgba.g) + 0.0722 * linear(rgba.b);
    (
        accent,
        if luminance > 0.179 {
            black(1.)
        } else {
            white(1.)
        },
    )
}

/// Selected text is tinted with the accent; light surfaces get a paler wash
/// so dark ink stays readable on top.
pub(crate) fn text_selection() -> Hsla {
    accent_color().opacity(if is_light() { 0.2 } else { 0.35 })
}

/// The composer's resting elevation: a solid surface casts a soft two-layer
/// drop in light mode, and the frosted dark box gets a deep contact shadow.
pub(crate) fn composer_shadow() -> Vec<gpui::BoxShadow> {
    if is_light() {
        vec![
            gpui::BoxShadow::new(px(0.), px(1.), black(0.05)).blur_radius(px(2.)),
            gpui::BoxShadow::new(px(0.), px(8.), black(0.08))
                .blur_radius(px(24.))
                .spread_radius(px(-5.)),
        ]
    } else {
        vec![
            gpui::BoxShadow::new(px(0.), px(1.), black(0.32)).blur_radius(px(1.)),
            gpui::BoxShadow::new(px(0.), px(12.), black(0.34))
                .blur_radius(px(30.))
                .spread_radius(px(-8.)),
        ]
    }
}

/// Focused and running composers gain a contained cyan halo: a tight rim
/// plus a soft bloom, never enough to obscure nearby transcript text.
pub(crate) fn composer_lift(focused: bool, active: bool) -> Vec<gpui::BoxShadow> {
    let mut shadows = composer_shadow();
    if focused || active {
        let level = if active { 1. } else { 0.75 };
        // A crisp rim in the active accent, then a restrained bloom. Focus
        // reads as a lit edge, never as a neon frame.
        shadows.push(
            gpui::BoxShadow::new(px(0.), px(0.), picked_accent().opacity(0.34 * level))
                .blur_radius(px(1.5))
                .spread_radius(px(1.)),
        );
        shadows.push(
            gpui::BoxShadow::new(px(0.), px(0.), brand_glow(0.13 * level))
                .blur_radius(px(24.))
                .spread_radius(px(-4.)),
        );
    }
    shadows
}

/// Light themes paint floating surfaces opaque instead of frosting them.
pub(crate) fn is_light() -> bool {
    TOKENS.with(|tokens| tokens.borrow().as_ref().is_some_and(|t| t.light))
}
/// The opaque card behind popovers and modals in light themes, and wherever
/// the renderer has no backdrop blur.
pub(crate) fn floating_fill() -> Hsla {
    let mut fill = if is_light() {
        inset_pane_fill()
    } else {
        pane_fill()
    };
    if is_light() {
        fill.l = fill.l.max(0.995);
    }
    fill.a = 1.;
    fill
}

pub(crate) fn composer_border(focused: bool) -> Hsla {
    if focused {
        // The lit edge takes the active accent so custom palettes keep their
        // voice instead of turning Native Code blue.
        picked_accent().opacity(if is_light() { 0.46 } else { 0.44 })
    } else {
        content(if is_light() { 0.1 } else { 0.085 })
    }
}

pub(crate) fn title_tab_fill(selected: bool, hovered: bool) -> Hsla {
    if selected {
        let alpha = match (is_light(), hovered) {
            (true, true) => 0.17,
            (true, false) => 0.125,
            (false, true) => 0.22,
            (false, false) => 0.16,
        };
        picked_accent().opacity(alpha)
    } else {
        content(if hovered { 0.07 } else { 0.04 })
    }
}

/// The plate for session tabs in the title bar.
/// Headline ink owns inactive dimming; the plate never fades its children.
/// Its icon tile sits as far from the left edge as from the top and bottom.
pub(crate) fn title_tab_plate(selected: bool, hovered: bool) -> Div {
    div()
        .h(px(TAB_PLATE_HEIGHT))
        .rounded_md()
        .pl(px(crate::tab_tile::tab_tile_inset()))
        .pr_2()
        .flex()
        .items_center()
        .bg(title_tab_fill(selected, hovered))
}
pub(crate) fn shell_fill() -> Hsla {
    if let Some(fill) = TOKENS.with(|t| t.borrow().as_ref().map(|t| t.shell)) {
        return fill;
    }
    if GLASS_PLATFORM {
        // #0d0d0d at 80%, with the stylesheet's #ebebeb 5% wash above it.
        rgba(0x1b1b1bcf).into()
    } else {
        rgb(0x181818).into()
    }
}
pub(crate) fn pane_fill() -> Hsla {
    if let Some(fill) = TOKENS.with(|t| t.borrow().as_ref().map(|t| t.pane)) {
        return fill;
    }
    if GLASS_PLATFORM {
        rgba(0x06060666).into()
    } else {
        rgb(CHAT).into()
    }
}
/// `--color-background-base`: the theme's opaque surface, also the ink on
/// solid `bg-content` buttons.
pub(crate) fn background_base() -> Hsla {
    let mut base = shell_fill();
    base.a = 1.;
    base
}
/// `--zen-rail`: ink 14% over the opaque base, the tree rails under tool
/// phases and orchestrator/operator rows. Opaque, so the curve and spine
/// overlapping where they meet don't stack into a brighter pixel.
pub(crate) fn rail_color() -> Hsla {
    let (base, ink) = (background_base().to_rgb(), content(1.).to_rgb());
    let mix = |b: f32, i: f32| b + (i - b) * 0.14;
    gpui::Rgba {
        r: mix(base.r, ink.r),
        g: mix(base.g, ink.g),
        b: mix(base.b, ink.b),
        a: 1.,
    }
    .into()
}
/// Apply to surrounding chrome, leaving the content on the window's glass.
pub(crate) fn inset_chrome_wash() -> Hsla {
    content(0.05)
}
/// The Focused layout's flat chat canvas: `#0f0f11` in the dark default
/// (and light equivalents on paper), replacing the old gradient atmosphere
/// so bubbles and cards are the only raised surfaces behind the conversation.
pub(crate) fn chat_surface() -> Hsla {
    if is_light() {
        rgb(0xffffff).into()
    } else {
        rgb(0x0f0f11).into()
    }
}
/// The Bots column and icon rail: a graphite `#141416` slightly lighter than
/// the chat canvas, with a quiet vertical hairline between the two.
pub(crate) fn sidebar_surface() -> Hsla {
    if is_light() {
        rgb(0xf7f7f8).into()
    } else {
        rgb(0x141416).into()
    }
}
pub(crate) fn inset_pane_fill() -> Hsla {
    TOKENS
        .with(|tokens| tokens.borrow().as_ref().map(|t| t.inset_pane))
        .unwrap_or_else(pane_fill)
}
pub(crate) fn icon(path: &'static str, side: f32) -> Svg {
    svg()
        .path(path)
        .size(px(side))
        .text_color(content(0.5))
        .flex_shrink_0()
}
/// A provider's brand fill for its icon tile, top and bottom of a gentle
/// gradient. `None` for a multicolour logo that keeps a light tile.
pub(crate) fn provider_tile(provider: &str) -> Option<(Hsla, Hsla)> {
    let (top, bottom) = match provider {
        "claude" => (0xE3876A, 0xD06A49),
        "antigravity" => return None,
        // The violet-to-pink of its mark.
        "omp" => (0xC45BE0, 0x8A5CF2),
        "cursor" | "grok" | "pi" | "fx" => (0x343434, 0x161616),
        "opencode" => (0x3B3636, 0x1F1C1C),
        "hermes" | "devin" | "mistral-vibe" => (0x3A3A3E, 0x1E1E22),
        // Codex: the blue of its mark's gradient.
        _ => (0x7A8CFF, 0x4048FF),
    };
    Some((rgb(top).into(), rgb(bottom).into()))
}

/// The provider's mark in white, to sit on its [`provider_tile`] colour.
/// A multicolour logo sits on a neutral tile in that tile's ink.
pub(crate) fn provider_glyph(provider: &str, side: f32) -> AnyElement {
    let (path, scale) = match provider {
        // A multicolour logo on a neutral tile: one colour, like the rest.
        "antigravity" => {
            return svg()
                .path("antigravity.svg")
                .size(px(side))
                .text_color(crate::tab_tile::tile_ink())
                .flex_shrink_0()
                .into_any_element();
        }
        // Codex's mark without the white disc behind it, so the prompt cut
        // out of it shows the tile's colour.
        "codex" => ("codex-glyph.svg", 1.),
        "claude" => ("claude.svg", 1.),
        "cursor" => ("cursor.svg", 1.),
        "grok" => ("grok.svg", 1.),
        "opencode" => ("opencode.svg", 1.),
        "pi" => ("pi.svg", 1.),
        "omp" => ("omp.svg", 1.),
        "fx" => ("fx.svg", 1.),
        "hermes" => ("hermes.svg", 0.72),
        "devin" => ("devin.svg", 0.88),
        "mistral-vibe" => ("mistral-vibe.svg", 1.),
        _ => ("codex-glyph.svg", 1.),
    };
    svg()
        .path(path)
        .size(px(side * scale))
        .text_color(gpui::white())
        .flex_shrink_0()
        .into_any_element()
}

pub(crate) fn provider_icon(provider: &str, side: f32) -> Div {
    if provider.starts_with("custom:") {
        return div()
            .size(px(side))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .child(icon("terminal", side));
    }
    let (path, monochrome, scale) = match provider {
        "claude" => ("claude.svg", false, 1.),
        "cursor" => ("cursor.svg", true, 1.),
        "grok" => ("grok.svg", true, 1.),
        "opencode" => ("opencode.svg", true, 1.),
        "antigravity" => ("antigravity.svg", false, 1.),
        "pi" => ("pi.svg", true, 1.),
        "omp" => ("omp.svg", false, 1.),
        "fx" => ("fx.svg", true, 1.),
        "hermes" => ("hermes.svg", true, 0.72),
        "devin" => ("devin.svg", true, 0.88),
        "mistral-vibe" => ("mistral-vibe.svg", true, 1.),
        _ => ("codex.svg", false, 1.),
    };
    // Like React's currentColor / CSS masks, GPUI's SVG mask follows the theme.
    // Image rendering preserves brand colors but has no inherited currentColor.
    let mark = if monochrome {
        svg()
            .path(path)
            .size(px(side * scale))
            .text_color(content(1.))
            .flex_shrink_0()
            .into_any_element()
    } else {
        img(path).size(px(side)).flex_shrink_0().into_any_element()
    };
    div()
        .size(px(side))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .child(mark)
}
pub(crate) fn icon_button(
    id: &'static str,
    label: &'static str,
    path: &'static str,
) -> Stateful<Div> {
    icon_button_hover(id, label, path, 0.1)
}
pub(crate) fn icon_button_hover(
    id: &'static str,
    label: &'static str,
    path: &'static str,
    hover_alpha: f32,
) -> Stateful<Div> {
    chrome_button(id, label, path, true, hover_alpha)
}
pub(crate) fn icon_button_enabled(
    id: &'static str,
    label: &'static str,
    path: &'static str,
    enabled: bool,
) -> Stateful<Div> {
    chrome_button(id, label, path, enabled, 0.1)
}
fn chrome_button(
    id: &'static str,
    label: &'static str,
    path: &'static str,
    enabled: bool,
    hover_alpha: f32,
) -> Stateful<Div> {
    div()
        .id(id)
        .role(Role::Button)
        .aria_label(label)
        .group("chrome-button")
        .cursor_pointer()
        .flex()
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .size(px(24.))
        .rounded_md()
        .text_color(content(if enabled { 0.5 } else { 0.25 }))
        .when(enabled, |d| {
            d.tab_index(0)
                .focus(crate::primitives::focus_ring)
                .hover(|s| s.bg(content(hover_alpha)).text_color(content(1.)))
        })
        .child(
            icon(path, 14.)
                .text_color(content(if enabled { 0.5 } else { 0.25 }))
                .when(enabled, |i| {
                    i.group_hover("chrome-button", |s| s.text_color(content(1.)))
                }),
        )
}
// `.primary-action` paints with literal white and black, not theme ink.
pub(crate) fn white(alpha: f32) -> Hsla {
    gpui::hsla(0., 0., 1., alpha)
}
pub(crate) fn black(alpha: f32) -> Hsla {
    gpui::hsla(0., 0., 0., alpha)
}

const SYNTAX_KEYS: [&str; 11] = [
    "keyword", "callable", "string", "type", "tag", "number", "comment", "property", "meta",
    "invalid", "heading",
];
fn syntax_palette(theme: &str, light: bool) -> [u32; 11] {
    static PALETTES: std::sync::OnceLock<serde_json::Value> = std::sync::OnceLock::new();
    let palettes = PALETTES.get_or_init(|| {
        serde_json::from_str(include_str!("../assets/editor-palettes.json"))
            .expect("bundled editor palettes")
    });
    let palette = palettes.get(theme).unwrap_or(&palettes["default"]);
    let palette = &palette[if light { "light" } else { "dark" }];
    SYNTAX_KEYS.map(|key| {
        u32::from_str_radix(
            palette[key]
                .as_str()
                .unwrap_or("#ebebeb")
                .trim_start_matches('#'),
            16,
        )
        .unwrap_or(0xebebeb)
    })
}
pub(crate) fn syntax_color(kind: &str) -> Hsla {
    let name = kind
        .strip_prefix("var(--syntax-")
        .and_then(|s| s.strip_suffix(')'));
    let index = if kind == "var(--color-markdown-heading)" {
        Some(10)
    } else {
        name.and_then(|name| SYNTAX_KEYS.iter().position(|key| *key == name))
    };
    index.map_or_else(
        || content(1.),
        |index| {
            let color = TOKENS
                .with(|t| t.borrow().as_ref().map(|t| t.syntax[index]))
                .unwrap_or_else(|| syntax_palette("default", false)[index]);
            rgb(color).into()
        },
    )
}

fn diff_palette(name: &str, light: bool) -> [u32; 4] {
    match (name, light) {
        ("colorblind", false) => [0x388bfd, 0xdb6d28, 0x79c0ff, 0xffa657],
        ("colorblind", true) => [0x0969da, 0xbc4c00, 0x0550ae, 0x953800],
        ("high-contrast", false) => [0x58a6ff, 0xf0883e, 0xcae8ff, 0xffdfb6],
        ("high-contrast", true) => [0x0550ae, 0x953800, 0x032563, 0x471700],
        (_, true) => [0x10b981, 0xf43f5e, 0x047857, 0xbe123c],
        _ => [0x10b981, 0xf43f5e, 0x6ee7b7, 0xfda4af],
    }
}
pub(crate) fn diff_foreground(add: bool) -> Hsla {
    let index = if add { 2 } else { 3 };
    let color = TOKENS
        .with(|t| t.borrow().as_ref().map(|t| t.diff[index]))
        .unwrap_or_else(|| diff_palette("default", false)[index]);
    rgb(color).into()
}
pub(crate) fn diff_background(add: bool, gutter: bool) -> Hsla {
    let index = if add { 0 } else { 1 };
    let (color, strong) = TOKENS
        .with(|t| t.borrow().as_ref().map(|t| (t.diff[index], t.diff_strong)))
        .unwrap_or((diff_palette("default", false)[index], false));
    let mut color: Hsla = rgb(color).into();
    color.a = match (gutter, strong) {
        (true, true) => 0.45,
        (true, false) => 0.25,
        (false, true) => 0.28,
        _ => 0.15,
    };
    color
}

#[cfg(test)]
mod composer_tests {
    use super::*;

    #[test]
    fn composer_surface_matches_react_dark_ink_and_solid_light_background() {
        struct Restore(Option<Tokens>);
        impl Drop for Restore {
            fn drop(&mut self) {
                TOKENS.with(|tokens| *tokens.borrow_mut() = self.0);
            }
        }
        let _restore = Restore(TOKENS.with(|tokens| *tokens.borrow()));
        let mut preferences = crate::settings::Preferences::default();
        configure(&preferences, false);
        assert_eq!(composer_fill(), content(0.03));
        assert_eq!(composer_blur(), 24.);
        assert_eq!(composer_border(false), content(0.085));
        assert_eq!(composer_border(true), picked_accent().opacity(0.44));

        preferences.theme = "light".into();
        preferences.theme_hue = 180;
        preferences.theme_saturation = 20;
        configure(&preferences, false);
        assert_eq!(composer_fill(), gpui::hsla(0.5, 0.2, 0.97, 1.));
        assert_eq!(composer_blur(), 0.);
        assert_eq!(composer_border(false), content(0.1));
        assert_eq!(composer_border(true), picked_accent().opacity(0.46));
    }

    #[test]
    fn project_colors_replace_the_app_colors_and_blend_in() {
        let preferences = crate::settings::Preferences::default();
        configure(&preferences, false);
        let app_accent = accent_color();
        let theme = native_code_core::project_appearance::ProjectTheme {
            accent_color: Some("#ef4444".into()),
            hue: 20,
            saturation: 40,
            ..Default::default()
        };
        assert!(configure_project(&preferences, Some(&theme), false, true));
        assert!(tweening());
        // The blend starts from the colors on screen.
        assert_eq!(accent_color(), app_accent);
        std::thread::sleep(TWEEN_LENGTH);
        configure_project(&preferences, Some(&theme), false, true);
        assert!(!tweening());
        assert_eq!(accent_color(), rgb(0xef4444).into());
        assert_eq!(picked_accent(), rgb(0xef4444).into());
        assert_eq!(shell_fill().h, 20. / 360.);
        // Without animation the app colors return at once.
        assert!(configure_project(&preferences, None, false, false));
        assert!(!tweening());
        assert_eq!(accent_color(), app_accent);
    }
}

#[cfg(test)]
mod chat_surface_tests {
    use super::*;

    struct Restore(Option<Tokens>);
    impl Drop for Restore {
        fn drop(&mut self) {
            TOKENS.with(|tokens| *tokens.borrow_mut() = self.0);
        }
    }

    fn relative_luminance(color: Hsla) -> f32 {
        let c = color.to_rgb();
        let linear = |v: f32| {
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * linear(c.r) + 0.7152 * linear(c.g) + 0.0722 * linear(c.b)
    }

    #[test]
    fn bot_identity_bubbles_keep_white_ink_aa_for_every_palette_color() {
        for color in [
            0x000000, 0xffffff, 0xe45206, 0xe86b5f, 0x22c55e, 0x3b82f6, 0xfacc15, 0xa855f7,
        ] {
            let fill = identity_bubble_fill(color);
            let (l_fill, l_ink) = (
                relative_luminance(fill),
                relative_luminance(identity_bubble_ink()),
            );
            let (hi, lo) = if l_fill > l_ink {
                (l_fill, l_ink)
            } else {
                (l_ink, l_fill)
            };
            let ratio = (hi + 0.05) / (lo + 0.05);
            assert!(
                ratio >= 4.4,
                "white ink keeps AA contrast on Bot identity {color:#08x}: {ratio}"
            );
        }
    }

    #[test]
    fn the_user_bubble_is_solid_and_its_ink_keeps_aa_contrast() {
        let _restore = Restore(TOKENS.with(|tokens| *tokens.borrow()));
        let mut preferences = crate::settings::Preferences::default();
        for (theme, accent) in [
            ("dark", None),
            ("light", None),
            ("dark", Some("#1e3a8a")),
            ("light", Some("#fde68a")),
        ] {
            preferences.theme = theme.into();
            preferences.accent_color = accent.map(Into::into);
            configure(&preferences, false);
            let fill = user_bubble_fill();
            assert!(fill.a >= 0.9, "the bubble reads as a solid surface");
            let (l_fill, l_ink) = (
                relative_luminance(fill),
                relative_luminance(user_bubble_ink()),
            );
            let (hi, lo) = if l_fill > l_ink {
                (l_fill, l_ink)
            } else {
                (l_ink, l_fill)
            };
            let ratio = (hi + 0.05) / (lo + 0.05);
            assert!(
                ratio >= 4.4,
                "bubble ink keeps AA contrast on {theme} {accent:?}: {ratio}"
            );
        }
    }

    #[test]
    fn the_reply_card_lifts_over_the_canvas_in_both_themes() {
        let _restore = Restore(TOKENS.with(|tokens| *tokens.borrow()));
        let mut preferences = crate::settings::Preferences::default();
        configure(&preferences, false);
        assert_eq!(assistant_card_fill(), rgb(0x1b1b1c).into());
        assert_eq!(bubble_chip_fill(), user_bubble_ink().opacity(0.14));
        preferences.theme = "light".into();
        configure(&preferences, false);
        let fill = assistant_card_fill().to_rgb();
        assert!(
            fill.r > 0.9 && fill.g > 0.9 && fill.b > 0.9,
            "the light card is white paper"
        );
    }
    #[test]
    fn identity_bubbles_keep_white_ink_aa_for_every_bot_palette_colour() {
        let _restore = Restore(TOKENS.with(|tokens| *tokens.borrow()));
        let mut preferences = crate::settings::Preferences::default();
        for theme in ["dark", "light"] {
            preferences.theme = theme.into();
            configure(&preferences, false);
            for color in native_code_core::project_appearance::BOT_COLORS {
                let fill = identity_bubble_fill(color);
                assert!(
                    contrast(fill, identity_bubble_ink()) >= 4.5,
                    "{theme} bot colour #{color:06x} keeps AA with white ink"
                );
                assert!(fill.a >= 0.99, "identity bubbles are solid surfaces");
            }
        }
    }
    #[test]
    fn flat_chat_and_sidebar_surfaces_match_the_reference_graphite() {
        let _restore = Restore(TOKENS.with(|tokens| *tokens.borrow()));
        let mut preferences = crate::settings::Preferences::default();
        configure(&preferences, false);
        assert_eq!(chat_surface(), rgb(0x0f0f11).into());
        assert_eq!(sidebar_surface(), rgb(0x141416).into());
        assert!(chroma(chat_surface()) <= 3. / 255. + 1e-4);
        assert!(chroma(sidebar_surface()) <= 3. / 255. + 1e-4);
        preferences.theme = "light".into();
        configure(&preferences, false);
        assert!(chat_surface().l > 0.95 && sidebar_surface().l > 0.9);
    }
    #[test]
    fn assistant_card_contrast_keeps_aa_in_both_themes() {
        let _restore = Restore(TOKENS.with(|tokens| *tokens.borrow()));
        let mut preferences = crate::settings::Preferences::default();
        for theme in ["dark", "light"] {
            preferences.theme = theme.into();
            configure(&preferences, false);
            assert!(
                contrast(content(1.), assistant_card_fill()) >= 4.5,
                "{theme} reply card keeps AA"
            );
        }
    }

    /// Channel spread of a color: zero means strictly achromatic.
    fn chroma(color: Hsla) -> f32 {
        let c = color.to_rgb();
        c.r.max(c.g).max(c.b) - c.r.min(c.g).min(c.b)
    }

    fn assert_achromatic(color: Hsla, what: &str) {
        assert!(
            chroma(color) <= 1. / 255. + 1e-4,
            "{what} carries chroma in the monochrome default: {color:?}"
        );
    }

    fn contrast(a: Hsla, b: Hsla) -> f32 {
        let (la, lb) = (relative_luminance(a), relative_luminance(b));
        let (hi, lo) = if la > lb { (la, lb) } else { (lb, la) };
        (hi + 0.05) / (lo + 0.05)
    }

    /// Alpha-composite `fg` over `bg`.
    fn over(fg: Hsla, bg: Hsla) -> Hsla {
        let (f, b) = (fg.to_rgb(), bg.to_rgb());
        let a = fg.a + b.a * (1. - fg.a);
        gpui::Rgba {
            r: (f.r * fg.a + b.r * b.a * (1. - fg.a)) / a,
            g: (f.g * fg.a + b.g * b.a * (1. - fg.a)) / a,
            b: (f.b * fg.a + b.b * b.a * (1. - fg.a)) / a,
            a,
        }
        .into()
    }

    #[test]
    fn the_chat_canvas_is_neutral_graphite_in_the_default_theme() {
        let _restore = Restore(TOKENS.with(|tokens| *tokens.borrow()));
        let mut preferences = crate::settings::Preferences::default();
        for theme in ["dark", "light"] {
            preferences.theme = theme.into();
            configure(&preferences, false);
            for (tone, what) in [
                (chat_canvas_base_top(), "base top"),
                (chat_canvas_base_bottom(), "base bottom"),
                (chat_canvas_glow(), "glow"),
                (chat_canvas_depth(), "depth"),
                (chat_canvas_dot(), "dot lattice"),
            ] {
                assert_achromatic(tone, &format!("{theme} canvas {what}"));
            }
        }
        // The atmosphere keeps its luminance structure, only without hue.
        preferences.theme = "dark".into();
        configure(&preferences, false);
        let (top, bottom) = (chat_canvas_base_top(), chat_canvas_base_bottom());
        assert!(top.l < 0.15 && bottom.l < 0.15, "dark canvas stays deep");
        assert!(top.l > bottom.l, "light enters from the top");
        assert!(chat_canvas_dot().a <= 0.05, "the lattice stays discrete");
        preferences.theme = "light".into();
        configure(&preferences, false);
        assert!(
            chat_canvas_base_top().l > 0.9 && chat_canvas_base_bottom().l > 0.85,
            "light canvas is paper"
        );
    }

    #[test]
    fn color_palettes_keep_their_chromatic_voice() {
        let _restore = Restore(TOKENS.with(|tokens| *tokens.borrow()));
        let mut preferences = crate::settings::Preferences::default();
        preferences.apply_workspace_theme("moss".into());
        configure(&preferences, false);
        assert!(!accent_is_neutral(), "moss keeps a chromatic accent");
        assert!(chroma(accent_color()) > 0.02, "moss accent keeps its hue");
        assert!(
            chroma(chat_canvas_base_top()) > 0.02,
            "the olive canvas returns with a color palette"
        );
        assert!(
            chroma(brand_cyan(0.5)) > 0.02,
            "brand light keeps its hue with a color palette"
        );
    }

    #[test]
    fn the_default_theme_is_strictly_achromatic() {
        let _restore = Restore(TOKENS.with(|tokens| *tokens.borrow()));
        let mut preferences = crate::settings::Preferences::default();
        for theme in ["dark", "light"] {
            preferences.theme = theme.into();
            configure(&preferences, false);
            assert!(
                accent_is_neutral(),
                "{theme}: the default accent is neutral"
            );
            for (color, what) in [
                (accent_color(), "accent"),
                (picked_accent(), "picked accent"),
                (accent_text(), "accent text"),
                (shell_fill(), "shell"),
                (pane_fill(), "pane"),
                (inset_pane_fill(), "inset pane"),
                (background_base(), "background base"),
                (floating_fill(), "floating fill"),
                (rail_color(), "rail"),
                (brand_cyan(0.5), "brand cyan"),
                (brand_azure(0.5), "brand azure"),
                (brand_glow(0.5), "brand glow"),
                (text_selection(), "text selection"),
                (user_bubble_fill(), "user bubble fill"),
                (user_bubble_ink(), "user bubble ink"),
                (draft_bubble_fill(), "draft bubble fill"),
                (draft_bubble_edge(), "draft bubble edge"),
                (title_tab_fill(true, false), "selected tab"),
                (title_tab_fill(true, true), "selected tab hover"),
                (title_tab_fill(false, true), "hovered tab"),
                (composer_border(true), "focused composer border"),
                (composer_border(false), "resting composer border"),
                (composer_fill(), "composer fill"),
                (assistant_card_fill(), "assistant card fill"),
                (bubble_chip_fill(), "bubble chip"),
                (content(1.), "content ink"),
                (content(0.5), "muted ink"),
                (primary_action(true).0, "primary action fill"),
                (primary_action(true).1, "primary action ink"),
                (primary_action(false).0, "disabled action fill"),
            ] {
                assert_achromatic(color, &format!("{theme} {what}"));
            }
            for shadow in composer_lift(true, true) {
                assert_achromatic(shadow.color, &format!("{theme} composer shadow"));
            }
            for row in crate::session_mark::spinner_rows() {
                assert_achromatic(rgb(row).into(), &format!("{theme} spinner row"));
            }
        }
    }

    #[test]
    fn the_default_theme_keeps_aa_contrast() {
        let _restore = Restore(TOKENS.with(|tokens| *tokens.borrow()));
        let mut preferences = crate::settings::Preferences::default();
        for theme in ["dark", "light"] {
            preferences.theme = theme.into();
            configure(&preferences, false);
            let base = background_base();
            assert!(
                contrast(content(1.), base) >= 4.5,
                "{theme} body ink keeps AA on the app surface"
            );
            // The quiet-label tier stays at its previous >=3:1 parity (AA for
            // graphical objects and large text); body ink above carries AA.
            assert!(
                contrast(over(content(0.5), base), base) >= 3.,
                "{theme} muted ink keeps its tier"
            );
            let (fill, ink) = primary_action(true);
            assert!(
                contrast(fill, ink) >= 4.5,
                "{theme} primary action keeps AA"
            );
            let bubble = over(user_bubble_fill(), chat_canvas_base_top());
            assert!(
                contrast(bubble, user_bubble_ink()) >= 4.5,
                "{theme} user bubble keeps AA"
            );
            let plate = over(title_tab_fill(true, false), base);
            assert!(
                contrast(content(1.), plate) >= 4.5,
                "{theme} selected tab label keeps AA"
            );
        }
    }

    #[test]
    fn bot_chrome_matches_normal_threads_in_the_monochrome_default() {
        let _restore = Restore(TOKENS.with(|tokens| *tokens.borrow()));
        let mut preferences = crate::settings::Preferences::default();
        // Every Bot gets exactly the same chrome as a normal thread: state
        // reads through luminance and the semantic amber, never through the
        // bot's own color — which stays on its avatar glyph only.
        for theme in ["dark", "light"] {
            preferences.theme = theme.into();
            configure(&preferences, false);
            for state in ["thinking", "working", "waiting", "blocked", "done", "idle"] {
                assert_eq!(
                    crate::shell::bot_state_color(state, 0xff0000),
                    crate::shell::bot_state_color(state, 0x00ff00),
                    "{theme} {state}: dock chrome must not depend on the bot color"
                );
                assert_eq!(
                    crate::monos::status_fill(state, 0xff0000),
                    crate::monos::status_fill(state, 0x00ff00),
                    "{theme} {state}: status dot must not depend on the bot color"
                );
            }
            // Status ink carries no bot color by construction; the "needs
            // you" signal keeps its semantic amber.
            assert_eq!(crate::monos::status_ink("working", 0.45), content(0.45));
            assert_eq!(crate::monos::status_ink("waiting", 0.45), status_warn());
            assert_eq!(
                crate::monos::status_fill("waiting", 0xff0000),
                status_warn(),
                "{theme}: waiting keeps the semantic warning tone"
            );
        }
        // Opt-in color palettes keep the per-bot tint, as before.
        preferences.theme = "dark".into();
        preferences.apply_workspace_theme("moss".into());
        configure(&preferences, false);
        assert_ne!(
            crate::shell::bot_state_color("working", 0xff0000),
            crate::shell::bot_state_color("working", 0x00ff00),
            "color palettes keep the per-bot tint"
        );
        assert_ne!(
            crate::monos::status_fill("working", 0xff0000),
            crate::monos::status_fill("working", 0x00ff00),
            "color palettes keep the per-bot tint"
        );
    }
}
