//! Frozen screen capture and crop encoding for Ask the screen.
//!
//! The capture lives only in memory while the overlay is open; only the
//! selected crop is encoded to a temporary PNG right before it is adopted by
//! the chosen thread or Bot.

use super::geometry::{MonitorGeometry, PhysicalPoint, PhysicalRect};
use image::RgbaImage;
use std::{
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct MonitorCapture {
    /// Platform monitor identifier (on Windows, HMONITOR as u64) used to match
    /// the capture slice with GPUI's `DisplayId`.
    pub display_id: Option<u64>,
    pub physical: PhysicalRect,
    pub scale: f32,
}

impl MonitorCapture {
    pub(crate) fn geometry(&self) -> MonitorGeometry {
        MonitorGeometry::new(self.physical, self.scale)
    }
}

/// The frozen desktop in physical pixels. Never written to disk as a whole.
#[derive(Clone)]
pub(crate) struct FrozenDesktop {
    pub bounds: PhysicalRect,
    pub image: RgbaImage,
    pub monitors: Vec<MonitorCapture>,
    pub cursor: Option<PhysicalPoint>,
}

impl FrozenDesktop {
    pub(crate) fn crop(&self, selection: PhysicalRect) -> Result<RgbaImage, String> {
        let rect = selection
            .intersect(&self.bounds)
            .ok_or_else(|| "The selected region is outside the captured screen.".to_owned())?;
        let x = (rect.x - self.bounds.x) as u32;
        let y = (rect.y - self.bounds.y) as u32;
        Ok(
            image::imageops::crop_imm(&self.image, x, y, rect.width as u32, rect.height as u32)
                .to_image(),
        )
    }

    /// One monitor's slice of the frozen desktop, in its native physical
    /// pixels, for that monitor's overlay window.
    pub(crate) fn monitor_image(&self, monitor: &MonitorCapture) -> Option<RgbaImage> {
        let rect = monitor.physical.intersect(&self.bounds)?;
        let x = (rect.x - self.bounds.x) as u32;
        let y = (rect.y - self.bounds.y) as u32;
        Some(
            image::imageops::crop_imm(&self.image, x, y, rect.width as u32, rect.height as u32)
                .to_image(),
        )
    }

    /// Monitor under a physical point, if any.
    pub(crate) fn monitor_at(&self, point: PhysicalPoint) -> Option<usize> {
        self.monitors
            .iter()
            .position(|monitor| monitor.physical.contains(point))
    }

    /// The capture's primary monitor: where the pointer is, else a monitor at
    /// the virtual origin, else the first one.
    pub(crate) fn focus_monitor(&self) -> usize {
        if let Some(index) = self.cursor.and_then(|cursor| self.monitor_at(cursor)) {
            return index;
        }
        self.monitors
            .iter()
            .position(|monitor| {
                monitor.physical.x == self.bounds.x && monitor.physical.y == self.bounds.y
            })
            .unwrap_or(0)
    }
}

pub(crate) fn encode_png(image: &RgbaImage) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    image
        .write_to(
            &mut std::io::Cursor::new(&mut bytes),
            image::ImageFormat::Png,
        )
        .map_err(|e| format!("Could not encode the selected region: {e}"))?;
    if bytes.len() as u64 > native_code_core::composer::MAX_EMBED_BYTES {
        return Err(
            "The selected region is too large to attach (20 MB maximum). Select a smaller area."
                .into(),
        );
    }
    Ok(bytes)
}

/// Encodes only the selected crop and writes it into the per-session staging
/// directory. The directory and file are removed on cancel/error; on success
/// the existing attachment adoption moves the file into the target thread.
pub(crate) fn write_crop_png(
    desktop: &FrozenDesktop,
    selection: PhysicalRect,
    staging_dir: &Path,
) -> Result<PathBuf, String> {
    let crop = desktop.crop(selection)?;
    let png = encode_png(&crop)?;
    let path = staging_dir.join(format!(
        "ask-screen-{}.png",
        native_code_core::mono::new_id()
    ));
    let result = (|| -> Result<PathBuf, String> {
        std::fs::create_dir_all(staging_dir)
            .map_err(|e| format!("Could not prepare the capture: {e}"))?;
        std::fs::write(&path, png).map_err(|e| format!("Could not save the capture: {e}"))?;
        Ok(path)
    })();
    if result.is_err() {
        let _ = std::fs::remove_dir_all(staging_dir);
    }
    result
}

pub(crate) fn staging_root() -> PathBuf {
    std::env::temp_dir().join("native-code-ask-screen")
}

pub(crate) fn new_staging_dir() -> PathBuf {
    staging_root().join(format!("ask-{}", native_code_core::mono::new_id()))
}

pub(crate) fn cleanup_staging_dir(dir: &Path) {
    let _ = std::fs::remove_dir_all(dir);
}

fn is_stale(modified: SystemTime, max_age: Duration) -> bool {
    modified.elapsed().is_ok_and(|age| age > max_age)
}

/// Removes abandoned staging directories from earlier crashes. Only our own
/// temporary PNGs live here; the frozen full-screen capture never does.
pub(crate) fn prune_stale_staging(max_age: Duration) {
    let root = staging_root();
    let Ok(entries) = std::fs::read_dir(&root) else {
        return;
    };
    for entry in entries.flatten() {
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if !meta.is_dir() {
            continue;
        }
        if meta
            .modified()
            .is_ok_and(|modified| is_stale(modified, max_age))
        {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
}

#[cfg(windows)]
mod platform {
    use super::{FrozenDesktop, MonitorCapture};
    use crate::ask_screen::geometry::{PhysicalPoint, PhysicalRect};
    use std::{ffi::c_void, mem::size_of};
    use windows::Win32::{
        Foundation::{HWND, LPARAM, RECT},
        Graphics::Gdi::{
            BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BitBlt, CreateCompatibleBitmap,
            CreateCompatibleDC, DIB_RGB_COLORS, DeleteDC, DeleteObject, EnumDisplayMonitors, GetDC,
            GetDIBits, GetMonitorInfoW, HDC, HGDIOBJ, HMONITOR, MONITORINFOEXW, ReleaseDC, SRCCOPY,
            SelectObject,
        },
        UI::{
            HiDpi::{
                DPI_AWARENESS_CONTEXT, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
                GetDpiForMonitor, MDT_EFFECTIVE_DPI, SetThreadDpiAwarenessContext,
            },
            WindowsAndMessaging::{
                GetCursorPos, GetForegroundWindow, GetSystemMetrics, IsWindow, IsWindowVisible,
                SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN,
                SetForegroundWindow,
            },
        },
    };

    struct DpiAwareness(DPI_AWARENESS_CONTEXT);
    impl Drop for DpiAwareness {
        fn drop(&mut self) {
            unsafe {
                SetThreadDpiAwarenessContext(self.0);
            }
        }
    }

    struct ScreenDc(HDC);
    impl Drop for ScreenDc {
        fn drop(&mut self) {
            unsafe {
                ReleaseDC(None, self.0);
            }
        }
    }

    struct MemoryDc(HDC);
    impl Drop for MemoryDc {
        fn drop(&mut self) {
            unsafe {
                let _ = DeleteDC(self.0);
            }
        }
    }

    struct Bitmap(windows::Win32::Graphics::Gdi::HBITMAP);
    impl Drop for Bitmap {
        fn drop(&mut self) {
            unsafe {
                let _ = DeleteObject(HGDIOBJ(self.0.0));
            }
        }
    }

    unsafe extern "system" fn collect_monitor(
        monitor: HMONITOR,
        _hdc: HDC,
        _rect: *mut RECT,
        data: LPARAM,
    ) -> windows::core::BOOL {
        let monitors = unsafe { &mut *(data.0 as *mut Vec<HMONITOR>) };
        monitors.push(monitor);
        windows::core::BOOL(1)
    }

    fn enumerate_monitors() -> Vec<(HMONITOR, PhysicalRect, f32)> {
        let mut handles: Vec<HMONITOR> = Vec::new();
        unsafe {
            let _ = EnumDisplayMonitors(
                None,
                None,
                Some(collect_monitor),
                LPARAM((&mut handles as *mut Vec<HMONITOR>) as isize),
            );
        }
        let mut monitors = Vec::new();
        for handle in handles {
            let mut info = MONITORINFOEXW::default();
            info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
            if !unsafe {
                GetMonitorInfoW(
                    handle,
                    &mut info.monitorInfo as *mut windows::Win32::Graphics::Gdi::MONITORINFO,
                )
            }
            .as_bool()
            {
                continue;
            }
            let rect = info.monitorInfo.rcMonitor;
            let physical = PhysicalRect::new(
                rect.left,
                rect.top,
                (rect.right - rect.left).max(0),
                (rect.bottom - rect.top).max(0),
            );
            if physical.is_empty() {
                continue;
            }
            let mut dpi_x = 96u32;
            let mut dpi_y = 96u32;
            let scale =
                if unsafe { GetDpiForMonitor(handle, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y) }
                    .is_ok()
                    && dpi_x > 0
                {
                    dpi_x as f32 / 96.0
                } else {
                    1.0
                };
            monitors.push((handle, physical, scale));
        }
        monitors.sort_by_key(|(_, rect, _)| (rect.y, rect.x));
        monitors
    }

    /// Captures the whole virtual desktop (all monitors, physical pixels) into
    /// memory. Runs off the UI thread; never writes a file.
    pub(crate) fn capture_desktop() -> Result<FrozenDesktop, String> {
        let previous_context =
            unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
        let _dpi = DpiAwareness(previous_context);

        let (vx, vy, width, height) = unsafe {
            (
                GetSystemMetrics(SM_XVIRTUALSCREEN),
                GetSystemMetrics(SM_YVIRTUALSCREEN),
                GetSystemMetrics(SM_CXVIRTUALSCREEN),
                GetSystemMetrics(SM_CYVIRTUALSCREEN),
            )
        };
        if width <= 0 || height <= 0 {
            return Err("Could not determine the desktop bounds.".into());
        }
        let bounds = PhysicalRect::new(vx, vy, width, height);

        let screen_dc_raw = unsafe { GetDC(None) };
        if screen_dc_raw.0.is_null() {
            return Err("Could not access the screen for capture.".into());
        }
        let screen_dc = ScreenDc(screen_dc_raw);
        let mem_dc_raw = unsafe { CreateCompatibleDC(Some(screen_dc.0)) };
        if mem_dc_raw.0.is_null() {
            return Err("Could not prepare a capture surface.".into());
        }
        let mem_dc = MemoryDc(mem_dc_raw);
        let bitmap_raw = unsafe { CreateCompatibleBitmap(screen_dc.0, width, height) };
        if bitmap_raw.0.is_null() {
            return Err("Could not allocate the capture bitmap.".into());
        }
        let bitmap = Bitmap(bitmap_raw);
        let previous = unsafe { SelectObject(mem_dc.0, HGDIOBJ(bitmap.0.0)) };
        if previous.0.is_null() {
            return Err("Could not select the capture bitmap.".into());
        }
        let blt = unsafe {
            BitBlt(
                mem_dc.0,
                0,
                0,
                width,
                height,
                Some(screen_dc.0),
                vx,
                vy,
                SRCCOPY,
            )
        };
        unsafe {
            SelectObject(mem_dc.0, previous);
        }
        blt.map_err(|_| "Could not copy the screen for capture.".to_owned())?;

        let mut header = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut pixels = vec![0u8; width as usize * height as usize * 4];
        let lines = unsafe {
            GetDIBits(
                mem_dc.0,
                bitmap.0,
                0,
                height as u32,
                Some(pixels.as_mut_ptr().cast::<c_void>()),
                &mut header,
                DIB_RGB_COLORS,
            )
        };
        if lines == 0 {
            return Err("Could not read the captured screen.".into());
        }
        // GDI gives top-down BGRA; GPUI expects RGBA. The alpha channel is
        // opaque because this is the frozen desktop, not a transparent layer.
        for pixel in pixels.as_chunks_mut::<4>().0 {
            pixel.swap(0, 2);
            pixel[3] = 255;
        }
        let image = image::RgbaImage::from_raw(width as u32, height as u32, pixels)
            .ok_or_else(|| "Could not assemble the captured screen.".to_owned())?;

        let mut monitors = enumerate_monitors()
            .into_iter()
            .map(|(handle, physical, scale)| MonitorCapture {
                display_id: Some(handle.0 as usize as u64),
                physical,
                scale,
            })
            .collect::<Vec<_>>();
        if monitors.is_empty() {
            monitors.push(MonitorCapture {
                display_id: None,
                physical: bounds,
                scale: 1.0,
            });
        }

        let mut cursor = windows::Win32::Foundation::POINT::default();
        let cursor = unsafe { GetCursorPos(&mut cursor) }
            .ok()
            .map(|_| PhysicalPoint {
                x: cursor.x,
                y: cursor.y,
            })
            .filter(|point| bounds.contains(*point));

        Ok(FrozenDesktop {
            bounds,
            image,
            monitors,
            cursor,
        })
    }

    pub(crate) fn foreground_window() -> Option<isize> {
        let hwnd = unsafe { GetForegroundWindow() };
        (!hwnd.0.is_null()).then_some(hwnd.0 as isize)
    }

    pub(crate) fn restore_foreground(raw: isize) {
        if raw == 0 {
            return;
        }
        let hwnd = HWND(raw as *mut c_void);
        unsafe {
            if IsWindow(Some(hwnd)).as_bool() && IsWindowVisible(hwnd).as_bool() {
                let _ = SetForegroundWindow(hwnd);
            }
        }
    }
}

#[cfg(not(windows))]
mod platform {
    use super::FrozenDesktop;

    pub(crate) fn capture_desktop() -> Result<FrozenDesktop, String> {
        Err("Ask the screen is available on Windows.".into())
    }

    pub(crate) fn foreground_window() -> Option<isize> {
        None
    }

    pub(crate) fn restore_foreground(_raw: isize) {}
}

pub(crate) use platform::{capture_desktop, foreground_window, restore_foreground};

#[cfg(test)]
mod tests {
    use super::*;

    fn pixel(x: u8, y: u8) -> image::Rgba<u8> {
        image::Rgba([x, y, x.wrapping_add(y), 255])
    }

    struct TempDir(PathBuf);
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn temp_dir(tag: &str) -> TempDir {
        let dir = std::env::temp_dir().join(format!(
            "native-code-ask-screen-test-{tag}-{}-{}",
            std::process::id(),
            native_code_core::mono::new_id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        TempDir(dir)
    }

    fn synthetic_desktop() -> FrozenDesktop {
        // Two monitors with mixed DPI and a secondary monitor left of primary.
        let bounds = PhysicalRect::new(-1920, 0, 4480, 1440);
        let mut image = RgbaImage::from_pixel(4480, 1440, image::Rgba([0, 0, 0, 255]));
        // Left monitor (-1920..0, 1920x1080) scale 1.0, value (10, 20).
        for y in 0..1080u32 {
            for x in 0..1920u32 {
                image.put_pixel(x, y, pixel(10, (y % 256) as u8));
            }
        }
        // Primary monitor (0..2560, 1440) scale 1.5, value (200, 30).
        for y in 0..1440u32 {
            for x in 1920..4480u32 {
                image.put_pixel(x, y, pixel(200, ((y + x) % 256) as u8));
            }
        }
        FrozenDesktop {
            bounds,
            image,
            monitors: vec![
                MonitorCapture {
                    display_id: Some(2),
                    physical: PhysicalRect::new(-1920, 0, 1920, 1080),
                    scale: 1.0,
                },
                MonitorCapture {
                    display_id: Some(1),
                    physical: PhysicalRect::new(0, 0, 2560, 1440),
                    scale: 1.5,
                },
            ],
            cursor: Some(PhysicalPoint { x: 1280, y: 600 }),
        }
    }

    #[test]
    fn crop_contains_only_the_selected_region_with_exact_dimensions() {
        let desktop = synthetic_desktop();
        // Selection spans the seam between the two monitors.
        let selection = PhysicalRect::new(-100, 50, 400, 200);
        let crop = desktop.crop(selection).unwrap();
        assert_eq!((crop.width(), crop.height()), (400, 200));
        assert_eq!(*crop.get_pixel(0, 0), pixel(10, 50));
        assert_eq!(*crop.get_pixel(99, 10), pixel(10, 60));
        assert_eq!(*crop.get_pixel(100, 0), pixel(200, (50 + 1920) as u8));
        assert_eq!(
            *crop.get_pixel(399, 199),
            pixel(200, ((249 + 1920 + 299) % 256) as u8)
        );

        // A selection on one monitor stays inside that monitor's pixels.
        let primary = PhysicalRect::new(1280, 600, 300, 150);
        let crop = desktop.crop(primary).unwrap();
        assert_eq!((crop.width(), crop.height()), (300, 150));
        assert_eq!(
            *crop.get_pixel(0, 0),
            pixel(200, ((600 + 1280 + 1920) % 256) as u8)
        );

        // Monitor slices map physical bounds into the virtual capture.
        let (left, right) = (&desktop.monitors[0], &desktop.monitors[1]);
        let left_image = desktop.monitor_image(left).unwrap();
        assert_eq!((left_image.width(), left_image.height()), (1920, 1080));
        assert_eq!(*left_image.get_pixel(0, 0), pixel(10, 0));
        let right_image = desktop.monitor_image(right).unwrap();
        assert_eq!((right_image.width(), right_image.height()), (2560, 1440));
        assert_eq!(*right_image.get_pixel(0, 0), pixel(200, (1920 % 256) as u8));
    }

    #[test]
    fn out_of_bounds_selections_are_rejected() {
        let desktop = synthetic_desktop();
        assert!(desktop.crop(PhysicalRect::new(5000, 0, 10, 10)).is_err());
        assert!(desktop.crop(PhysicalRect::new(0, 0, 0, 10)).is_err());
    }

    #[test]
    fn payload_is_a_png_with_only_the_crop_and_the_existing_pipeline_accepts_it() {
        let desktop = synthetic_desktop();
        let selection = PhysicalRect::new(-100, 50, 400, 200);
        let temp = temp_dir("payload");
        let staging = temp.0.join("staging");
        let path = write_crop_png(&desktop, selection, &staging).unwrap();
        let file_name = path.file_name().unwrap().to_owned();
        assert_eq!(
            std::fs::read_dir(&staging).unwrap().count(),
            1,
            "staging holds only the selected crop"
        );
        let bytes = std::fs::read(&path).unwrap();
        assert_eq!(&bytes[..8], &[137, 80, 78, 71, 13, 10, 26, 10]);
        let decoded = image::load_from_memory(&bytes).unwrap().to_rgba8();
        assert_eq!(
            (decoded.width(), decoded.height()),
            (selection.width as u32, selection.height as u32)
        );
        assert_eq!(*decoded.get_pixel(0, 0), pixel(10, 50));
        assert_eq!(
            *decoded.get_pixel(100, 0),
            pixel(200, ((50 + 1920) % 256) as u8)
        );

        // The existing attachment pipeline validates it and adopts it into a
        // thread's attachments directory (moving it out of temp staging).
        native_code_core::composer::validate_attachments(std::slice::from_ref(&path)).unwrap();
        let payload = native_code_core::composer::image_payload(&path)
            .unwrap()
            .unwrap();
        assert_eq!(payload.mime, "image/png");
        let store =
            native_code_core::store::Store::open_desktop(&temp.0.join("sessions.db")).unwrap();
        let summary = store.create("codex", temp.0.to_str().unwrap()).unwrap();
        let adopted = store
            .adopt_attachments(
                summary.id,
                &staging,
                vec![path.clone()],
                std::slice::from_ref(&path),
            )
            .unwrap();
        let expected = store
            .thread_attachments_dir(summary.id)
            .unwrap()
            .unwrap()
            .join(file_name);
        assert_eq!(adopted, vec![expected.clone()]);
        assert!(!path.exists());
        assert!(expected.is_file());
        assert_eq!(
            expected.parent().unwrap().file_name().unwrap(),
            "attachments"
        );
    }

    #[test]
    fn cancel_cleanup_removes_staging_and_never_creates_a_full_screenshot() {
        let desktop = synthetic_desktop();
        let temp = temp_dir("cancel");
        let staging = temp.0.join("ask-session");
        let path = write_crop_png(&desktop, PhysicalRect::new(10, 10, 50, 50), &staging).unwrap();
        assert!(path.is_file());
        cleanup_staging_dir(&staging);
        assert!(!staging.exists());
        assert!(!path.exists());
        assert!(!temp.0.join("full-screen.png").exists());
        // The frozen desktop itself is memory-only; no API writes it.
        assert_eq!(desktop.image.width(), 4480);
    }

    #[test]
    fn pruning_keeps_fresh_staging_and_removes_stale_entries() {
        let root = staging_root();
        let fresh = root.join(format!(
            "ask-test-fresh-{}-{}",
            std::process::id(),
            native_code_core::mono::new_id()
        ));
        std::fs::create_dir_all(&fresh).unwrap();
        prune_stale_staging(Duration::from_secs(24 * 3600));
        assert!(fresh.exists(), "a live session must not be pruned");
        cleanup_staging_dir(&fresh);
        assert!(!fresh.exists());
        assert!(super::is_stale(
            SystemTime::now() - Duration::from_secs(48 * 3600),
            Duration::from_secs(24 * 3600)
        ));
        assert!(!super::is_stale(
            SystemTime::now(),
            Duration::from_secs(24 * 3600)
        ));
    }
}
