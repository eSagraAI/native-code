//! Screen capture on X11: one read of the root window, which spans every
//! monitor. Wayland does not let an app read the screen or place the overlay.
use super::{FrozenDesktop, MonitorCapture};
use crate::{
    ask_screen::geometry::{PhysicalPoint, PhysicalRect},
    platform::x11,
};
use x11rb::{
    connection::Connection,
    protocol::xproto::{ConnectionExt, ImageFormat, ImageOrder, Screen},
    rust_connection::RustConnection,
};

const WAYLAND: &str =
    "Ask the screen needs an X11 session: Wayland does not let apps read the screen.";

fn connect() -> Result<(RustConnection, usize), String> {
    if crate::platform::wayland() {
        return Err(WAYLAND.into());
    }
    RustConnection::connect(None).map_err(|error| format!("Could not reach the display: {error}"))
}

pub(crate) fn capture_desktop() -> Result<FrozenDesktop, String> {
    let (connection, index) = connect()?;
    let screen = &connection.setup().roots[index];
    let (width, height) = (screen.width_in_pixels, screen.height_in_pixels);
    let reply = connection
        .get_image(
            ImageFormat::Z_PIXMAP,
            screen.root,
            0,
            0,
            width,
            height,
            u32::MAX,
        )
        .map_err(|error| error.to_string())
        .and_then(|cookie| cookie.reply().map_err(|error| error.to_string()))
        .map_err(|error| format!("Could not copy the screen: {error}"))?;
    let little_endian = connection.setup().image_byte_order == ImageOrder::LSB_FIRST;
    let pixels = to_rgba(reply.data, reply.depth, screen, little_endian)?;
    let image = image::RgbaImage::from_raw(width.into(), height.into(), pixels)
        .ok_or("Could not assemble the captured screen.")?;
    let bounds = PhysicalRect::new(0, 0, width.into(), height.into());
    let cursor = connection
        .query_pointer(screen.root)
        .ok()
        .and_then(|cookie| cookie.reply().ok())
        .map(|pointer| PhysicalPoint {
            x: pointer.root_x.into(),
            y: pointer.root_y.into(),
        });
    Ok(FrozenDesktop {
        bounds,
        image,
        // GPUI has one display per X screen, numbered like the screen, whatever
        // the monitors: one overlay covers them all. Its scale is only known to
        // the window system, so `overlay_monitors` fits it to the display.
        monitors: vec![MonitorCapture {
            display_id: Some(index as u64),
            physical: bounds,
            scale: 1.,
        }],
        cursor,
    })
}

/// X11 hands out 32-bit pixels laid out by the screen's visual; the rest of the
/// app works in RGBA.
fn to_rgba(
    mut data: Vec<u8>,
    depth: u8,
    screen: &Screen,
    little_endian: bool,
) -> Result<Vec<u8>, String> {
    let expected = usize::from(screen.width_in_pixels) * usize::from(screen.height_in_pixels) * 4;
    let visual = screen
        .allowed_depths
        .iter()
        .flat_map(|depth| &depth.visuals)
        .find(|visual| visual.visual_id == screen.root_visual);
    let standard = visual.is_some_and(|visual| {
        (visual.red_mask, visual.green_mask, visual.blue_mask) == (0xFF0000, 0xFF00, 0xFF)
    });
    if !matches!(depth, 24 | 32) || data.len() != expected || !standard {
        return Err(format!(
            "This screen's color format is not supported ({depth} bits)."
        ));
    }
    for pixel in data.as_chunks_mut::<4>().0 {
        if little_endian {
            pixel.swap(0, 2);
        } else {
            pixel.rotate_left(1);
        }
        pixel[3] = 255;
    }
    Ok(data)
}

pub(crate) fn foreground_window() -> Option<isize> {
    x11::focused().map(|window| window as isize)
}

pub(crate) fn restore_foreground(raw: isize) {
    if let Ok(window) = u32::try_from(raw) {
        x11::focus(window);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use x11rb::protocol::xproto::{Depth, Visualtype};

    fn screen(red: u32) -> Screen {
        Screen {
            width_in_pixels: 2,
            height_in_pixels: 1,
            root_visual: 9,
            allowed_depths: vec![Depth {
                depth: 24,
                visuals: vec![Visualtype {
                    visual_id: 9,
                    red_mask: red,
                    green_mask: 0xFF00,
                    blue_mask: 0xFF,
                    ..Default::default()
                }],
            }],
            ..Default::default()
        }
    }

    #[test]
    fn x11_pixels_become_opaque_rgba() {
        let little = to_rgba(vec![3, 2, 1, 0, 30, 20, 10, 0], 24, &screen(0xFF0000), true);
        assert_eq!(little.unwrap(), [1, 2, 3, 255, 10, 20, 30, 255]);
        let big = to_rgba(
            vec![0, 1, 2, 3, 0, 10, 20, 30],
            24,
            &screen(0xFF0000),
            false,
        );
        assert_eq!(big.unwrap(), [1, 2, 3, 255, 10, 20, 30, 255]);
    }

    #[test]
    fn unusual_screens_are_refused() {
        let screen_ = screen(0xFF0000);
        assert!(to_rgba(vec![0; 8], 16, &screen_, true).is_err());
        assert!(to_rgba(vec![0; 4], 24, &screen_, true).is_err());
        assert!(to_rgba(vec![0; 8], 24, &screen(0x3FF00000), true).is_err());
    }
}
