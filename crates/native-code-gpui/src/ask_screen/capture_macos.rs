//! Screen capture on macOS: ScreenCaptureKit from macOS 14, and the window
//! server's own copy before it. Both need the Screen Recording permission;
//! without it macOS hands out the wallpaper alone, so nothing is captured.
use super::{FrozenDesktop, MonitorCapture};
use crate::{
    ask_screen::geometry::{PhysicalPoint, PhysicalRect},
    platform::macos,
};
use block2::RcBlock;
use objc2::{AnyThread, rc::Retained, runtime::AnyClass};
use objc2_core_foundation::{CFRetained, CGPoint, CGRect, CGSize};
use objc2_core_graphics::{
    CGBitmapContextCreate, CGColorSpace, CGContext, CGDirectDisplayID, CGDisplayBounds,
    CGDisplayCopyDisplayMode, CGDisplayMode, CGError, CGEvent, CGGetActiveDisplayList, CGImage,
    CGImageAlphaInfo, kCGColorSpaceSRGB,
};
use objc2_foundation::{NSArray, NSError};
use objc2_screen_capture_kit::{
    SCContentFilter, SCScreenshotManager, SCShareableContent, SCStreamConfiguration,
};
use std::{ptr::NonNull, sync::mpsc, time::Duration};

/// ScreenCaptureKit answers from another process, which may be stuck.
const ANSWER: Duration = Duration::from_secs(10);

struct Display {
    id: CGDirectDisplayID,
    /// In points from the main screen's top left corner.
    bounds: CGRect,
    pixels: (usize, usize),
}

/// Something retained, on its way from the queue that made it.
struct Sent<T>(T);
// SAFETY: images and shareable content are immutable once handed out.
unsafe impl<T> Send for Sent<T> {}

pub(crate) fn capture_desktop() -> Result<FrozenDesktop, String> {
    if !macos::reads_screen() {
        return Err(crate::platform::SCREEN_DENIED.into());
    }
    let displays = displays();
    let (scale, bounds) = canvas(&displays).ok_or("Could not find a screen to capture.")?;
    let mut pixels = vec![0u8; bounds.width as usize * bounds.height as usize * 4];
    {
        let context = context(&mut pixels, bounds)?;
        let images = images(&displays)?;
        for (display, image) in displays.iter().zip(&images) {
            let area = physical(display.bounds, scale);
            // The context counts rows from the bottom.
            let rect = CGRect::new(
                CGPoint::new(
                    f64::from(area.x - bounds.x),
                    f64::from(bounds.bottom() - area.bottom()),
                ),
                CGSize::new(f64::from(area.width), f64::from(area.height)),
            );
            CGContext::draw_image(Some(&context), rect, Some(image));
        }
    }
    for pixel in pixels.as_chunks_mut::<4>().0 {
        pixel[3] = 255;
    }
    let image = image::RgbaImage::from_raw(bounds.width as u32, bounds.height as u32, pixels)
        .ok_or("Could not assemble the captured screen.")?;
    let cursor = CGEvent::new(None).map(|event| {
        let at = CGEvent::location(Some(&event));
        PhysicalPoint {
            x: (at.x * scale) as i32,
            y: (at.y * scale) as i32,
        }
    });
    Ok(FrozenDesktop {
        bounds,
        image,
        monitors: displays
            .iter()
            .map(|display| MonitorCapture {
                display_id: Some(display.id.into()),
                physical: physical(display.bounds, scale),
                scale: scale as f32,
            })
            .collect(),
        cursor: cursor.filter(|point| bounds.contains(*point)),
    })
}

fn displays() -> Vec<Display> {
    let mut ids = [0; 16];
    let mut count = 0;
    // SAFETY: the list has the room it is told.
    let error = unsafe { CGGetActiveDisplayList(ids.len() as u32, ids.as_mut_ptr(), &mut count) };
    if error != CGError::Success {
        return Vec::new();
    }
    ids[..count as usize]
        .iter()
        .map(|&id| {
            let bounds = CGDisplayBounds(id);
            let mode = CGDisplayCopyDisplayMode(id);
            let mode = mode.as_deref();
            let pixels = (
                CGDisplayMode::pixel_width(mode),
                CGDisplayMode::pixel_height(mode),
            );
            Display {
                id,
                bounds,
                pixels: if pixels.0 > 0 && pixels.1 > 0 {
                    pixels
                } else {
                    (bounds.size.width as usize, bounds.size.height as usize)
                },
            }
        })
        .collect()
}

/// One scale for every screen, the sharpest one's. With a scale each, a Retina
/// screen would overlap its neighbours and a selection could not cross them.
fn canvas(displays: &[Display]) -> Option<(f64, PhysicalRect)> {
    let scale = displays
        .iter()
        .map(|display| display.pixels.0 as f64 / display.bounds.size.width)
        .fold(1., f64::max);
    let bounds = displays
        .iter()
        .map(|display| physical(display.bounds, scale))
        .reduce(|all, next| {
            let (x, y) = (all.x.min(next.x), all.y.min(next.y));
            PhysicalRect::new(
                x,
                y,
                all.right().max(next.right()) - x,
                all.bottom().max(next.bottom()) - y,
            )
        })?;
    (!bounds.is_empty()).then_some((scale, bounds))
}

fn physical(area: CGRect, scale: f64) -> PhysicalRect {
    let edge = |value: f64| (value * scale).round() as i32;
    let (x, y) = (edge(area.origin.x), edge(area.origin.y));
    PhysicalRect::new(
        x,
        y,
        edge(area.origin.x + area.size.width) - x,
        edge(area.origin.y + area.size.height) - y,
    )
}

fn context(pixels: &mut [u8], bounds: PhysicalRect) -> Result<CFRetained<CGContext>, String> {
    // SAFETY: the buffer holds `height` rows of `width` RGBA pixels and
    // outlives the context, which the caller drops first.
    unsafe {
        let space = CGColorSpace::with_name(Some(kCGColorSpaceSRGB));
        CGBitmapContextCreate(
            pixels.as_mut_ptr().cast(),
            bounds.width as usize,
            bounds.height as usize,
            8,
            bounds.width as usize * 4,
            space.as_deref(),
            CGImageAlphaInfo::PremultipliedLast.0,
        )
    }
    .ok_or_else(|| "Could not prepare a capture surface.".into())
}

fn images(displays: &[Display]) -> Result<Vec<CFRetained<CGImage>>, String> {
    if AnyClass::get(c"SCScreenshotManager").is_none() {
        return displays
            .iter()
            .map(|display| {
                #[allow(deprecated)]
                objc2_core_graphics::CGDisplayCreateImage(display.id)
                    .ok_or_else(|| "Could not copy the screen.".to_owned())
            })
            .collect();
    }
    let content = shareable()?;
    // SAFETY: plain getters and initializers of live objects.
    let shared = unsafe { content.displays() };
    displays
        .iter()
        .map(|display| unsafe {
            let shared = shared
                .iter()
                .find(|shared| shared.displayID() == display.id)
                .ok_or("A screen was unplugged during the capture. Try again.")?;
            let filter = SCContentFilter::initWithDisplay_excludingWindows(
                SCContentFilter::alloc(),
                &shared,
                &NSArray::new(),
            );
            let settings = SCStreamConfiguration::new();
            settings.setWidth(display.pixels.0);
            settings.setHeight(display.pixels.1);
            settings.setShowsCursor(false);
            screenshot(&filter, &settings)
        })
        .collect()
}

fn shareable() -> Result<Retained<SCShareableContent>, String> {
    let (sender, receiver) = mpsc::channel();
    let done = RcBlock::new(
        move |content: *mut SCShareableContent, error: *mut NSError| {
            // SAFETY: the block's arguments are valid or null while it runs.
            let content = unsafe { Retained::retain(content) };
            let _ = sender.send(Sent(content.ok_or_else(|| describe(error))));
        },
    );
    // SAFETY: the block takes what this call sends it.
    unsafe { SCShareableContent::getShareableContentWithCompletionHandler(&done) };
    answer(&receiver)
}

fn screenshot(
    filter: &SCContentFilter,
    settings: &SCStreamConfiguration,
) -> Result<CFRetained<CGImage>, String> {
    let (sender, receiver) = mpsc::channel();
    let done = RcBlock::new(move |image: *mut CGImage, error: *mut NSError| {
        // SAFETY: the block's arguments are valid or null while it runs.
        let image = NonNull::new(image).map(|image| unsafe { CFRetained::retain(image) });
        let _ = sender.send(Sent(image.ok_or_else(|| describe(error))));
    });
    // SAFETY: the block takes what this call sends it.
    unsafe {
        SCScreenshotManager::captureImageWithFilter_configuration_completionHandler(
            filter,
            settings,
            Some(&done),
        );
    }
    answer(&receiver)
}

fn answer<T>(receiver: &mpsc::Receiver<Sent<Result<T, String>>>) -> Result<T, String> {
    receiver
        .recv_timeout(ANSWER)
        .map_err(|_| "macOS did not answer the screen capture. Try again.".to_owned())?
        .0
}

fn describe(error: *mut NSError) -> String {
    // SAFETY: valid or null while the completion handler runs.
    match unsafe { error.as_ref() } {
        Some(error) => format!(
            "Could not copy the screen: {}",
            error.localizedDescription()
        ),
        None => "Could not copy the screen.".into(),
    }
}

pub(crate) fn foreground_window() -> Option<isize> {
    macos::focused()
}

pub(crate) fn restore_foreground(raw: isize) {
    macos::focus(raw);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn display(x: f64, y: f64, width: f64, height: f64, density: usize) -> Display {
        Display {
            id: 1,
            bounds: CGRect::new(CGPoint::new(x, y), CGSize::new(width, height)),
            pixels: (width as usize * density, height as usize * density),
        }
    }

    #[test]
    fn mixed_screens_share_the_sharpest_scale_and_stay_side_by_side() {
        let retina = display(0., 0., 1680., 1050., 2);
        let left = display(-1920., -30., 1920., 1080., 1);
        let beside = physical(left.bounds, 2.);
        let (scale, bounds) = canvas(&[retina, left]).unwrap();
        assert_eq!(scale, 2.);
        assert_eq!(bounds, PhysicalRect::new(-3840, -60, 7200, 2160));
        assert_eq!(beside.right(), 0);
        assert!(canvas(&[]).is_none());
    }

    #[test]
    fn the_canvas_is_written_as_rgba() {
        let mut pixels = vec![0u8; 8];
        let area = PhysicalRect::new(0, 0, 2, 1);
        {
            let context = context(&mut pixels, area).unwrap();
            CGContext::set_rgb_fill_color(Some(&context), 1., 0., 0., 1.);
            CGContext::fill_rect(
                Some(&context),
                CGRect::new(CGPoint::new(0., 0.), CGSize::new(1., 1.)),
            );
        }
        assert_eq!(pixels, [255, 0, 0, 255, 0, 0, 0, 0]);
    }
}
