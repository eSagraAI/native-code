//! The dock's colours. It floats over other apps, so its body is opaque and
//! follows only the light or dark side of the theme.
use gpui::{Background, Hsla, linear_color_stop, linear_gradient, rgb, rgba};

#[derive(Clone, Copy)]
pub(super) struct Tokens {
    /// The body, the panel and everything that melts into them.
    pub body: Hsla,
    pub menu: Hsla,
    pub surface: Hsla,
    pub raised: Hsla,
    pub control: Hsla,
    pub control_active: Hsla,
    pub edge: Hsla,
    pub edge_strong: Hsla,
    pub wash: Hsla,
    pub text: Hsla,
    pub soft: Hsla,
    pub muted: Hsla,
    pub dim: Hsla,
    /// What is drawn on a fill of `text`.
    pub inverse: Hsla,
    pub success: Hsla,
    pub waiting: Hsla,
    pub danger: Hsla,
}

pub(super) fn tokens() -> Tokens {
    let solid = |value: u32| -> Hsla { rgb(value).into() };
    let clear = |value: u32| -> Hsla { rgba(value).into() };
    if crate::theme::is_light() {
        Tokens {
            body: solid(0xe8e8eb),
            menu: solid(0xffffff),
            surface: solid(0xffffff),
            raised: solid(0xfcfcfc),
            control: solid(0xf0f0f2),
            control_active: solid(0xe0e0e4),
            edge: clear(0x14141412),
            edge_strong: clear(0x1414141a),
            wash: clear(0x1414140d),
            text: solid(0x141414),
            soft: solid(0x3a3a3c),
            muted: solid(0x66666b),
            dim: solid(0x8e8e93),
            inverse: solid(0xffffff),
            success: solid(0x1fa85a),
            waiting: solid(0xf08a00),
            danger: solid(0xc0141d),
        }
    } else {
        Tokens {
            body: solid(0x0d0d0d),
            menu: solid(0x141414),
            surface: solid(0x212121),
            raised: solid(0x2a2a2a),
            control: solid(0x242424),
            control_active: solid(0x303030),
            edge: clear(0xffffff12),
            edge_strong: clear(0xffffff1c),
            wash: clear(0xffffff0f),
            text: solid(0xffffff),
            soft: solid(0xdcdcdc),
            muted: solid(0x979797),
            dim: solid(0x6a6a6a),
            inverse: solid(0x141414),
            success: solid(0x31cf76),
            waiting: solid(0xff9412),
            danger: solid(0xff6069),
        }
    }
}

/// A round bead lit from above.
pub(super) fn bead(top: u32, bottom: u32) -> Background {
    linear_gradient(
        180.,
        linear_color_stop(rgb(top), 0.),
        linear_color_stop(rgb(bottom), 1.),
    )
}

pub(super) const UNREAD: (u32, u32) = (0x7a5590, 0x4d2b61);
pub(super) const WAITING: (u32, u32) = (0xff9c1f, 0xc96510);
pub(super) const ON_BEAD: u32 = 0xf7f1e6;
/// The three beads that hop while a seat works.
pub(super) const WORKING: [(u32, u32); 3] = [
    (0xb48ad0, 0x7d5597),
    (0x73bd96, 0x43805f),
    (0xe0568a, 0xa92a58),
];
/// The light that runs along the strip while something waits, from its ends
/// to its middle.
pub(super) const WAVE: [u32; 5] = [0x74f5c6, 0x6cb4fb, 0xb56afa, 0xfa6cbd, 0xffb87a];

/// `over` laid on `base` at `amount`.
pub(super) fn mix(base: Hsla, over: Hsla, amount: f32) -> Hsla {
    let (a, b) = (gpui::Rgba::from(base), gpui::Rgba::from(over));
    let blend = |a: f32, b: f32| a + (b - a) * amount;
    gpui::Rgba {
        r: blend(a.r, b.r),
        g: blend(a.g, b.g),
        b: blend(a.b, b.b),
        a: 1.,
    }
    .into()
}
