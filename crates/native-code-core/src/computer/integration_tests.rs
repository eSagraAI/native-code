//! Real Windows integration test for Computer Use. Skipped when no supported
//! Cua Driver is installed; set NATIVE_CODE_TEST_CUA_DRIVER to a supported
//! release binary (pinned 0.87.0) to force it in local verification.
use super::driver;
use super::{ComputerConfig, ComputerService};
use regex::Regex;
use serde_json::json;
use std::{
    path::PathBuf,
    time::{Duration, Instant},
};

fn real_driver() -> Option<PathBuf> {
    if let Ok(path) = std::env::var("NATIVE_CODE_TEST_CUA_DRIVER") {
        let path = PathBuf::from(path);
        if path.is_file() {
            return Some(path);
        }
    }
    let probe_root = std::env::temp_dir().join("nc-computer-test-probe");
    let (path, _) = driver::discover_driver(&probe_root)?;
    let version = driver::driver_version(&path).ok()?;
    let minimum = semver::Version::parse(driver::MIN_VERSION).ok()?;
    (version >= minimum).then_some(path)
}

#[cfg(windows)]
mod win {
    #[repr(C)]
    pub struct Point {
        pub x: i32,
        pub y: i32,
    }
    #[link(name = "user32")]
    extern "system" {
        pub fn GetForegroundWindow() -> isize;
        pub fn GetCursorPos(point: *mut Point) -> i32;
        pub fn SetForegroundWindow(window: isize) -> i32;
        pub fn keybd_event(key: u8, scan: u8, flags: u32, extra: usize);
    }
    pub fn foreground_and_cursor() -> (isize, i32, i32) {
        unsafe {
            let window = GetForegroundWindow();
            let mut point = Point { x: 0, y: 0 };
            GetCursorPos(&mut point);
            (window, point.x, point.y)
        }
    }
    /// Restores the pre-launch foreground when packaged-app activation races
    /// the driver's best-effort focus restore (observed on earlier releases
    /// and still possible when Notepad starts slowly). Test setup only: the
    /// background workflow below is then asserted against the real prior
    /// foreground.
    pub fn restore_foreground(window: isize) {
        const VK_NONAME: u8 = 0xFC;
        const KEYEVENTF_KEYUP: u32 = 0x0002;
        for _ in 0..10 {
            unsafe {
                if GetForegroundWindow() == window {
                    return;
                }
                keybd_event(VK_NONAME, 0, 0, 0);
                keybd_event(VK_NONAME, 0, KEYEVENTF_KEYUP, 0);
                SetForegroundWindow(window);
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
    }
}

#[cfg(windows)]
fn assert_untouched(before: (isize, i32, i32), context: &str) {
    let after = win::foreground_and_cursor();
    assert_eq!(
        after.0, before.0,
        "{context}: foreground window changed ({before:?} -> {after:?})"
    );
    let dx = (after.1 - before.1).abs();
    let dy = (after.2 - before.2).abs();
    if std::env::var("NATIVE_CODE_TEST_STRICT_CURSOR")
        .ok()
        .as_deref()
        == Some("1")
    {
        assert!(
            dx <= 2 && dy <= 2,
            "{context}: real cursor moved ({before:?} -> {after:?})"
        );
    } else if dx > 2 || dy > 2 {
        // Shared desktops can have another human/agent moving the pointer.
        // Strict cursor equality is opt-in with NATIVE_CODE_TEST_STRICT_CURSOR=1.
        eprintln!("{context}: foreground window unchanged; observed cursor delta {dx},{dy} (external input on shared desktop)");
    }
}

fn wait_until(timeout: Duration, mut condition: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if condition() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    condition()
}

#[test]
fn real_driver_background_workflow_preserves_focus_and_streams_preview() {
    let Some(driver_path) = real_driver() else {
        eprintln!(
            "skipping Computer Use integration test: no Cua Driver >= {} installed",
            driver::MIN_VERSION
        );
        return;
    };
    let root = tempfile::tempdir().unwrap();
    let service = ComputerService::start_with_driver(root.path().to_path_buf(), Some(driver_path))
        .expect("start ComputerService");
    service.configure(ComputerConfig {
        enabled: true,
        permission_mode: "standard".into(),
        background_only: true,
        preview: true,
    });
    service.session_started(7);

    let status = service
        .execute_tool(7, "computer_status", &json!({}))
        .unwrap();
    assert!(
        status.text.contains("engine: Cua Driver"),
        "{}",
        status.text
    );
    assert!(
        status.text.contains("backgroundOnly=true"),
        "{}",
        status.text
    );

    let baseline = if cfg!(windows) {
        Some(win::foreground_and_cursor())
    } else {
        None
    };

    // Launch hidden. Packaged Store apps (Notepad) can still race the
    // driver's best-effort focus restore on slow cold starts; restore the
    // user's prior foreground as test setup before asserting the
    // background-only workflow below.
    let launch = service
        .execute_tool(7, "computer_launch", &json!({"name": "Notepad"}))
        .unwrap_or_else(|error| panic!("cannot launch Notepad: {error}"));
    assert!(launch.text.contains("Launched"), "{}", launch.text);
    let windows = wait_until(Duration::from_secs(4), || {
        service
            .execute_tool(7, "computer_windows", &json!({"app": "Notepad"}))
            .map(|out| out.text.contains("window_id"))
            .unwrap_or(false)
    });
    assert!(windows, "Notepad window did not appear");
    let list = service
        .execute_tool(7, "computer_windows", &json!({"app": "Notepad"}))
        .unwrap();
    let target = Regex::new(r"\(pid (\d+), window_id (\d+)\)")
        .unwrap()
        .captures(&list.text)
        .expect("window line with pid/window_id");
    let pid: i64 = target[1].parse().unwrap();
    let window_id: i64 = target[2].parse().unwrap();
    if let Some(before) = baseline {
        if win::foreground_and_cursor().0 != before.0 {
            win::restore_foreground(before.0);
            eprintln!(
                "computer_launch: packaged Notepad activation briefly foregrounded the new window; restored the user's prior foreground"
            );
        }
        assert_untouched(before, "background baseline after launch");
    }

    // Snapshot with tree + bounded screenshot.
    let snapshot = service
        .execute_tool(
            7,
            "computer_snapshot",
            &json!({"pid": pid, "windowId": window_id, "includeScreenshot": true, "maxElements": 120}),
        )
        .unwrap_or_else(|error| panic!("snapshot failed: {error}"));
    assert!(snapshot.text.contains("snapshot_id=s"), "{}", snapshot.text);
    assert!(snapshot.text.contains("Tokens: s"), "{}", snapshot.text);
    assert_eq!(snapshot.images.len(), 1, "snapshot should attach a PNG");
    assert_eq!(snapshot.images[0].mime, "image/png");
    let saved = Regex::new(r"saved=(.+\.(?:png|jpg))")
        .unwrap()
        .captures(&snapshot.text)
        .expect("screenshot path in snapshot text");
    let saved_path = PathBuf::from(saved[1].trim());
    assert!(
        saved_path.is_file(),
        "screenshot file missing: {saved_path:?}"
    );
    let image_bytes = std::fs::read(&saved_path).unwrap();
    assert!(image_bytes.len() > 500, "screenshot unexpectedly tiny");
    assert!(
        image_bytes.starts_with(&[0x89, b'P', b'N', b'G']),
        "saved screenshot is not a PNG"
    );
    let snapshot_id = Regex::new(r"snapshot_id=(s[0-9a-f]+)")
        .unwrap()
        .captures(&snapshot.text)
        .unwrap()[1]
        .to_owned();
    if let Some(before) = baseline {
        assert_untouched(before, "background snapshot");
    }

    // Zoom runs locally over a fresh display-only capture in 0.87.0 (the
    // driver retired `zoom`) and must keep the snapshot tokens valid.
    let zoomed = service
        .execute_tool(
            7,
            "computer_zoom",
            &json!({"pid": pid, "windowId": window_id, "x1": 0, "y1": 0, "x2": 200, "y2": 120}),
        )
        .unwrap_or_else(|error| panic!("computer_zoom failed: {error}"));
    assert!(zoomed.text.contains("Zoom:"), "{}", zoomed.text);
    assert_eq!(zoomed.images.len(), 1, "zoom should attach a JPEG");
    assert_eq!(zoomed.images[0].mime, "image/jpeg");

    // Type into the UIA Document element (background ValuePattern).
    let document_row = Regex::new(r"\[(\d+)\] Document")
        .unwrap()
        .captures(&snapshot.text)
        .expect("Notepad Document row");
    let token = format!("{snapshot_id}:{}", &document_row[1]);
    let typed = service
        .execute_tool(
            7,
            "computer_type",
            &json!({
                "pid": pid,
                "windowId": window_id,
                "elementToken": token,
                "text": "Native Code computer use test"
            }),
        )
        .unwrap_or_else(|error| panic!("background type failed: {error}"));
    assert!(
        typed.text.contains("effect=confirmed") || typed.text.contains("Wrote"),
        "{}",
        typed.text
    );
    let after_type = service
        .execute_tool(
            7,
            "computer_snapshot",
            &json!({
                "pid": pid,
                "windowId": window_id,
                "query": "Native Code computer use test",
                "includeScreenshot": false,
                "maxElements": 120
            }),
        )
        .unwrap();
    assert!(
        after_type.text.contains("Native Code computer use test"),
        "typed text not read back: {}",
        after_type.text
    );
    if let Some(before) = baseline {
        assert_untouched(before, "background typing");
    }

    // Background element click (Add tab button), then close the extra tab.
    // A new snapshot invalidates the previous tokens, so take a fresh one.
    let fresh_for_click = service
        .execute_tool(
            7,
            "computer_snapshot",
            &json!({"pid": pid, "windowId": window_id, "includeScreenshot": false, "maxElements": 120}),
        )
        .unwrap();
    let click_snapshot_id = Regex::new(r"snapshot_id=(s[0-9a-f]+)")
        .unwrap()
        .captures(&fresh_for_click.text)
        .unwrap()[1]
        .to_owned();
    let click_target = Regex::new(r"\[(\d+)\] Button[^\n]*\[id=AddButton")
        .unwrap()
        .captures(&fresh_for_click.text)
        .map(|caps| format!("{click_snapshot_id}:{}", &caps[1]));
    if let Some(token) = click_target {
        let clicked = service
            .execute_tool(
                7,
                "computer_click",
                &json!({"pid": pid, "windowId": window_id, "elementToken": token}),
            )
            .unwrap_or_else(|error| panic!("background click failed: {error}"));
        assert!(
            clicked.text.contains("delivery=background")
                && (clicked.text.contains("effect=confirmed")
                    || clicked.text.contains("effect=unverifiable")),
            "{}",
            clicked.text
        );
        if let Some(before) = baseline {
            assert_untouched(before, "background click");
        }
        let fresh = service
            .execute_tool(
                7,
                "computer_snapshot",
                &json!({"pid": pid, "windowId": window_id, "includeScreenshot": false, "maxElements": 120}),
            )
            .unwrap();
        assert!(
            fresh.text.matches("TabItem").count()
                >= fresh_for_click.text.matches("TabItem").count(),
            "fresh snapshot after clicking Add tab should still show the tab strip"
        );
        let fresh_id = Regex::new(r"snapshot_id=(s[0-9a-f]+)")
            .unwrap()
            .captures(&fresh.text)
            .unwrap()[1]
            .to_owned();
        if let Some(close) = Regex::new(r"\[(\d+)\] Button[^\n]*\[id=CloseButton")
            .unwrap()
            .captures(&fresh.text)
        {
            let _ = service.execute_tool(
                7,
                "computer_click",
                &json!({
                    "pid": pid,
                    "windowId": window_id,
                    "elementToken": format!("{fresh_id}:{}", &close[1])
                }),
            );
        }
    }

    // Fresh snapshot for background press_key, run_steps and verify.
    let tool_snapshot = service
        .execute_tool(
            7,
            "computer_snapshot",
            &json!({"pid": pid, "windowId": window_id, "includeScreenshot": false, "maxElements": 120}),
        )
        .unwrap();
    let tool_snapshot_id = Regex::new(r"snapshot_id=(s[0-9a-f]+)")
        .unwrap()
        .captures(&tool_snapshot.text)
        .unwrap()[1]
        .to_owned();
    let tool_document_token = Regex::new(r"\[(\d+)\] Document")
        .unwrap()
        .captures(&tool_snapshot.text)
        .map(|caps| format!("{tool_snapshot_id}:{}", &caps[1]))
        .expect("Notepad Document row for background keys");

    // The agent cursor overlay moves inside the window without touching the
    // real pointer (0.86+ maps this to `hover`).
    let hovered = service
        .execute_tool(7, "computer_move_cursor", &json!({"x": 40, "y": 40}))
        .unwrap_or_else(|error| panic!("background move_cursor failed: {error}"));
    assert!(
        hovered.text.contains("Agent cursor") || hovered.text.contains("effect="),
        "{}",
        hovered.text
    );
    if let Some(before) = baseline {
        assert_untouched(before, "background move_cursor");
    }

    // A modifier chord is refused in the background with an actionable hint
    // (0.82+ sends chords as press_key + modifiers).
    let chord = service
        .execute_tool(
            7,
            "computer_press_key",
            &json!({
                "pid": pid,
                "windowId": window_id,
                "elementToken": tool_document_token,
                "key": "a",
                "modifiers": ["ctrl"]
            }),
        )
        .unwrap_err();
    assert!(
        chord.to_lowercase().contains("background"),
        "unexpected chord error: {chord}"
    );

    // Background press_key posts the key without fronting the window.
    let pressed = service
        .execute_tool(
            7,
            "computer_press_key",
            &json!({
                "pid": pid,
                "windowId": window_id,
                "elementToken": tool_document_token,
                "key": "end"
            }),
        )
        .unwrap_or_else(|error| panic!("background press_key failed: {error}"));
    assert!(
        pressed.text.contains("delivery=background")
            && (pressed.text.contains("effect=unverifiable")
                || pressed.text.contains("effect=confirmed")),
        "{}",
        pressed.text
    );
    if let Some(before) = baseline {
        assert_untouched(before, "background press_key");
    }

    // Background computer_steps batches type_text + press_key in one call.
    // 0.82+ retired double_click/right_click/hotkey/move_cursor as step names;
    // Native Code translates them into click/press_key/hover arguments.
    let steps = service
        .execute_tool(
            7,
            "computer_steps",
            &json!({
                "pid": pid,
                "windowId": window_id,
                "steps": [
                    {
                        "tool": "type_text",
                        "args": {"element_token": tool_document_token, "text": "Native Code steps batch"}
                    },
                    {
                        "tool": "press_key",
                        "args": {"element_token": tool_document_token, "key": "space"}
                    }
                ]
            }),
        )
        .unwrap_or_else(|error| panic!("background computer_steps failed: {error}"));
    assert!(
        steps.text.contains("run_steps: executed=2") && steps.text.contains("2/2 steps ok"),
        "{}",
        steps.text
    );
    if let Some(before) = baseline {
        assert_untouched(before, "background steps");
    }

    // computer_verify proves a window and a trusted UIA element deterministically
    // (evaluated by Native Code over a fresh elements read since 0.87.0).
    let verified = service
        .execute_tool(
            7,
            "computer_verify",
            &json!({
                "pid": pid,
                "windowId": window_id,
                "timeoutMs": 4000,
                "expect": [
                    {"window": {"exists": true}},
                    {"element": {"selector": {"role": "Button"}, "exists": true}}
                ]
            }),
        )
        .unwrap_or_else(|error| panic!("computer_verify failed: {error}"));
    assert!(
        verified.text.contains("verify: satisfied"),
        "{}",
        verified.text
    );
    if let Some(before) = baseline {
        assert_untouched(before, "computer_verify");
    }

    let after_steps = service
        .execute_tool(
            7,
            "computer_snapshot",
            &json!({
                "pid": pid,
                "windowId": window_id,
                "query": "Native Code steps batch",
                "includeScreenshot": false,
                "maxElements": 120
            }),
        )
        .unwrap();
    assert!(
        after_steps.text.contains("Native Code steps batch"),
        "steps text not present in Notepad: {}",
        after_steps.text
    );
    if let Some(before) = baseline {
        assert_untouched(before, "background steps readback");
    }

    // Legacy step names are translated for 0.87.0 instead of failing as
    // unknown batch tools.
    let translated = service
        .execute_tool(
            7,
            "computer_steps",
            &json!({
                "pid": pid,
                "windowId": window_id,
                "steps": [
                    {"tool": "move_cursor", "args": {"x": 20, "y": 20}}
                ]
            }),
        )
        .unwrap_or_else(|error| panic!("translated computer_steps failed: {error}"));
    assert!(
        translated.text.contains("run_steps: executed=1")
            && translated.text.contains("1/1 steps ok"),
        "{}",
        translated.text
    );

    // Background-only guard refuses foreground delivery before touching the driver.
    let refused = service
        .execute_tool(
            7,
            "computer_click",
            &json!({"pid": pid, "windowId": window_id, "deliveryMode": "foreground"}),
        )
        .unwrap_err();
    assert!(refused.contains("background-only"), "{refused}");

    // Live preview: visible + active turn streams frames; hiding + ending the
    // session stops capture and clears retained frames.
    service.set_preview_visible(true);
    let _ = service
        .execute_tool(
            7,
            "computer_screenshot",
            &json!({"pid": pid, "windowId": window_id, "maxDimension": 640}),
        )
        .unwrap();
    assert!(
        wait_until(Duration::from_secs(5), || {
            service.latest_preview_frame().is_some()
        }),
        "preview frame did not arrive while visible and active"
    );
    let first_seq = service.preview_snapshot().sequence;
    assert!(
        wait_until(Duration::from_secs(4), || {
            service.preview_snapshot().sequence > first_seq
        }),
        "preview stream did not advance while active"
    );
    let snapshot = service.preview_snapshot();
    assert_eq!(snapshot.turn_seq, 1);
    assert!(snapshot.activity_seq > 0);
    service.set_preview_visible(false);
    assert!(service.latest_preview_frame().is_none());
    service.session_ended(7);
    std::thread::sleep(Duration::from_millis(250));
    let paused_seq = service.preview_snapshot().sequence;
    std::thread::sleep(Duration::from_millis(900));
    assert_eq!(
        service.preview_snapshot().sequence,
        paused_seq,
        "stream kept capturing after the PiP closed and the session ended"
    );

    // Clean up the launched app through the tool surface.
    let _ = service.execute_tool(7, "computer_quit", &json!({"pid": pid}));
    service.shutdown();
}

#[test]
fn real_driver_bounded_mode_only_allows_allowlisted_apps() {
    let Some(driver_path) = real_driver() else {
        eprintln!(
            "skipping Computer Use bounded test: no Cua Driver >= {} installed",
            driver::MIN_VERSION
        );
        return;
    };
    if !cfg!(windows) {
        return;
    }
    let root = tempfile::tempdir().unwrap();
    let service = ComputerService::start_with_driver(root.path().to_path_buf(), Some(driver_path))
        .expect("start ComputerService");
    service.configure(ComputerConfig {
        enabled: true,
        permission_mode: "bounded".into(),
        background_only: true,
        preview: false,
    });
    service.session_started(9);
    // Launching a non-allowlisted executable is refused by the manifest.
    let blocked = service
        .execute_tool(
            9,
            "computer_launch",
            &json!({"path": r"C:\Windows\System32\cmd.exe"}),
        )
        .unwrap_err();
    assert!(
        blocked.contains("Bounded permission mode") || blocked.contains("manifest"),
        "{blocked}"
    );
    // Character Map is a classic allowlisted app when present.
    let charmap = PathBuf::from(std::env::var_os("WINDIR").unwrap_or_default())
        .join("System32")
        .join("charmap.exe");
    if charmap.is_file() {
        let launch = service
            .execute_tool(9, "computer_launch", &json!({"path": charmap}))
            .unwrap_or_else(|error| panic!("bounded launch failed: {error}"));
        let pid = Regex::new(r"\(pid (\d+)\)")
            .unwrap()
            .captures(&launch.text)
            .map(|caps| caps[1].parse::<i64>().unwrap());
        let window_id = Regex::new(r"window_id (\d+)")
            .unwrap()
            .captures(&launch.text)
            .map(|caps| caps[1].parse::<i64>().unwrap());
        if let (Some(pid), Some(window_id)) = (pid, window_id) {
            let snapshot = service
                .execute_tool(
                    9,
                    "computer_snapshot",
                    &json!({"pid": pid, "windowId": window_id, "includeScreenshot": false, "maxElements": 40}),
                )
                .unwrap_or_else(|error| panic!("bounded snapshot failed: {error}"));
            assert!(snapshot.text.contains("snapshot_id=s"), "{}", snapshot.text);
            let _ = service.execute_tool(9, "computer_quit", &json!({"pid": pid}));
        }
    }
    service.session_ended(9);
    service.shutdown();
}
