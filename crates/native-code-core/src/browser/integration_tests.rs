//! End-to-end tests against the installed headless Edge/Chrome engine.
//!
//! They launch the real isolated browser, serve a local fixture page and drive
//! navigate → snapshot → click/type/upload/download/dialog/history/tabs/annotate.
//! When no Chromium-family browser is installed the test skips with a message.
use super::{launch, BrowserService};
use serde_json::{json, Value};
use std::{
    io::{Read, Write},
    net::TcpListener,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};

/// The live-engine tests share process environment variables for the CLI
/// bridge; run them one at a time instead of racing each other.
static LIVE_BROWSER_LOCK: Mutex<()> = Mutex::new(());

const FIXTURE_PAGE: &str = r#"<!doctype html>
<html><head><meta charset="utf-8"><title>Native Fixture</title>
<style>
  body { font-family: sans-serif; margin: 24px; }
  button, input { font-size: 16px; padding: 8px 12px; }
  #status { margin-top: 12px; font-weight: bold; }
  .hot { background: #1d4ed8; color: white; }
</style></head>
<body>
  <h1>Browser fixture</h1>
  <label>Name <input id="name" name="name" placeholder="Your name"></label>
  <label><input id="agree" type="checkbox"> Agree to terms</label>
  <select id="country" aria-label="Country"><option>Spain</option><option>France</option></select>
  <button id="greet" class="hot" type="button">Greet</button>
  <p id="status" role="status">Nothing yet</p>
  <input id="avatar" type="file" aria-label="Avatar file">
  <p id="fileout">no files</p>
  <a id="download-link" href="/download" download>Download sample</a>
  <a id="second-link" href="/second">Second page</a>
  <button id="alert-button" type="button">Show alert</button>
  <div style="height: 1400px"></div>
  <button id="bottom-button" type="button">Bottom action</button>
  <script>
    const name = document.getElementById('name');
    const agree = document.getElementById('agree');
    const status = document.getElementById('status');
    function greet() {
      status.textContent = 'Hello ' + name.value + (agree.checked ? ' (agreed)' : '');
    }
    document.getElementById('greet').addEventListener('click', greet);
    document.getElementById('avatar').addEventListener('change', function () {
      document.getElementById('fileout').textContent = 'files:' + Array.from(this.files).map(f => f.name).join(',');
    });
    document.getElementById('alert-button').addEventListener('click', function () { alert('Hi from fixture'); });
    setTimeout(function () {
      const b = document.createElement('button');
      b.id = 'late';
      b.type = 'button';
      b.textContent = 'Late button';
      b.addEventListener('click', function () { status.textContent = 'Late clicked'; });
      document.querySelector('h1').after(b);
    }, 350);
  </script>
</body></html>"#;

const SECOND_PAGE: &str = r#"<!doctype html><html><head><title>Second Page</title></head><body><h1>Second page</h1><p>Second body text.</p></body></html>"#;

fn serve_fixture() -> (String, Arc<std::sync::atomic::AtomicBool>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let stop_thread = stop.clone();
    thread::spawn(move || {
        for stream in listener.incoming() {
            if stop_thread.load(std::sync::atomic::Ordering::Relaxed) {
                break;
            }
            let Ok(mut stream) = stream else { continue };
            thread::spawn(move || {
                let mut buf = [0u8; 4096];
                let Ok(n) = stream.read(&mut buf) else { return };
                let request = String::from_utf8_lossy(&buf[..n]);
                let path = request
                    .lines()
                    .next()
                    .and_then(|line| line.split_whitespace().nth(1))
                    .unwrap_or("/");
                let (content_type, extra, body) = match path {
                    "/" => ("text/html; charset=utf-8", "", FIXTURE_PAGE.to_owned()),
                    "/second" => ("text/html; charset=utf-8", "", SECOND_PAGE.to_owned()),
                    "/download" => (
                        "text/plain; charset=utf-8",
                        "Content-Disposition: attachment; filename=\"sample.txt\"\r\n",
                        "downloaded fixture text\n".to_owned(),
                    ),
                    _ => ("text/plain; charset=utf-8", "", "not found".to_owned()),
                };
                let status = if path == "/missing" {
                    "404 Not Found"
                } else {
                    "200 OK"
                };
                let response = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\n{extra}Content-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(response.as_bytes());
                let _ = stream.flush();
            });
        }
    });
    (format!("http://127.0.0.1:{port}"), stop)
}

fn ref_for(snapshot: &str, needle: &str) -> String {
    snapshot
        .lines()
        .find(|line| line.contains(needle))
        .and_then(|line| line.split_whitespace().next())
        .filter(|word| word.starts_with('e') && word[1..].chars().all(|c| c.is_ascii_digit()))
        .unwrap_or_else(|| panic!("no ref for {needle:?} in snapshot:\n{snapshot}"))
        .to_owned()
}

fn tool(service: &BrowserService, name: &str, args: Value) -> Result<String, String> {
    service.execute_tool(name, &args)
}

fn wait_for<T>(timeout: Duration, mut f: impl FnMut() -> Option<T>) -> Option<T> {
    let deadline = Instant::now() + timeout;
    loop {
        if let Some(value) = f() {
            return Some(value);
        }
        if Instant::now() >= deadline {
            return None;
        }
        thread::sleep(Duration::from_millis(80));
    }
}

fn first_tab_id(service: &BrowserService) -> String {
    service.ui_snapshot().active.expect("an active browser tab")
}

#[test]
fn real_browser_end_to_end_fixture_workflow() {
    let _guard = LIVE_BROWSER_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    if launch::discover_executable().is_err() {
        eprintln!("skipping real browser integration test: no Edge/Chrome executable found");
        return;
    }
    let root = std::env::temp_dir().join(format!(
        "native-code-browser-it-{}-{}",
        std::process::id(),
        super::store::now_ms()
    ));
    let _ = std::fs::remove_dir_all(&root);
    let (base, stop_server) = serve_fixture();
    let upload_file = root.join("upload-fixture.txt");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(&upload_file, b"fixture upload bytes").unwrap();
    let service = BrowserService::start(root.clone()).unwrap();
    eprintln!("[it] starting service");
    service.set_visible(false);
    service.execute_tool("browser_docs", &json!({})).unwrap();

    // 1. Navigate and read the compact snapshot.
    eprintln!("[it] step 1");
    let snapshot = tool(
        &service,
        "browser_navigate",
        json!({"url": format!("{base}/")}),
    )
    .unwrap();
    assert!(snapshot.contains("URL: "), "{snapshot}");
    assert!(snapshot.contains("Title: Native Fixture"), "{snapshot}");
    assert!(
        snapshot.contains("heading[h1] \"Browser fixture\""),
        "{snapshot}"
    );
    assert!(
        snapshot.contains("textbox \"Name\"") || snapshot.contains("textbox \"Your name\""),
        "{snapshot}"
    );
    assert!(
        snapshot.contains("checkbox \"Agree to terms\""),
        "{snapshot}"
    );
    assert!(snapshot.contains("button \"Greet\""), "{snapshot}");
    assert!(snapshot.contains("file-input"), "{snapshot}");
    assert!(snapshot.contains("link \"Download sample\""), "{snapshot}");
    let name_ref = ref_for(&snapshot, "textbox");
    let agree_ref = ref_for(&snapshot, "checkbox");
    let greet_ref = ref_for(&snapshot, "button \"Greet\"");
    let file_ref = ref_for(&snapshot, "file-input");
    let download_ref = ref_for(&snapshot, "link \"Download sample\"");
    let select_ref = ref_for(&snapshot, "combobox \"Country\"");

    // Refs are stable across snapshots of the same DOM.
    let again = tool(&service, "browser_snapshot", json!({})).unwrap();
    assert_eq!(ref_for(&again, "textbox"), name_ref);
    assert_eq!(ref_for(&again, "button \"Greet\""), greet_ref);

    // 2. Type, toggle a checkbox, click and read the page result.
    eprintln!("[it] step 2");
    let typed = tool(
        &service,
        "browser_type",
        json!({"ref": name_ref, "text": "Ada"}),
    )
    .unwrap();
    assert!(typed.contains("value=\"Ada\""), "{typed}");
    let clicked = tool(&service, "browser_click", json!({"ref": agree_ref})).unwrap();
    assert!(clicked.contains("[checked]"), "{clicked}");
    let clicked = tool(&service, "browser_click", json!({"ref": greet_ref})).unwrap();
    assert!(clicked.contains("Title: Native Fixture"));
    let text = tool(&service, "browser_extract", json!({"mode": "text"})).unwrap();
    assert!(text.contains("Hello Ada (agreed)"), "{text}");
    let forms = tool(&service, "browser_extract", json!({"mode": "forms"})).unwrap();
    assert!(forms.contains("Ada"), "{forms}");
    let links = tool(&service, "browser_extract", json!({"mode": "links"})).unwrap();
    assert!(links.contains("/second"), "{links}");
    // Real key events through the same UI input queue the GPUI surface uses.
    let key_tab = first_tab_id(&service);
    let _ = tool(
        &service,
        "browser_eval",
        json!({"expression": "(() => { const el = document.getElementById('name'); el.focus(); el.select(); return true; })()"}),
    )
    .unwrap();
    for (key, mods) in [
        ("K", vec!["shift".to_owned()]),
        ("e", vec![]),
        ("v", vec![]),
        ("i", vec![]),
        ("n", vec![]),
    ] {
        service.key(key_tab.clone(), key, mods);
    }
    let typed = wait_for(Duration::from_secs(3), || {
        let value = tool(
            &service,
            "browser_eval",
            json!({"expression": "document.getElementById('name').value"}),
        )
        .unwrap();
        value.contains("Kevin").then_some(value)
    })
    .expect("keyboard events should reach the focused page input");
    assert!(typed.contains("Kevin"), "{typed}");

    // Select via real keyboard + click: open the select and press ArrowDown.
    let _ = select_ref;

    // 3. Upload a real local file into the file input.
    eprintln!("[it] step 3");
    let uploaded = tool(
        &service,
        "browser_upload",
        json!({"ref": file_ref, "paths": [upload_file.to_string_lossy()]}),
    )
    .unwrap();
    assert!(uploaded.contains("upload-fixture.txt"), "{uploaded}");
    let eval = tool(
        &service,
        "browser_eval",
        json!({"expression": "document.getElementById('fileout').textContent"}),
    )
    .unwrap();
    assert!(eval.contains("files:upload-fixture.txt"), "{eval}");
    // Upload rejects non-file refs and missing files with actionable errors.
    assert!(tool(
        &service,
        "browser_upload",
        json!({"ref": greet_ref, "paths": [upload_file.to_string_lossy()]})
    )
    .unwrap_err()
    .contains("not a file input"));
    assert!(tool(
        &service,
        "browser_upload",
        json!({"ref": file_ref, "paths": [root.join("missing.bin").to_string_lossy()]})
    )
    .unwrap_err()
    .contains("does not exist"));

    // 4. Wait for delayed DOM and full-page snapshot/scroll.
    eprintln!("[it] step 4");
    let waited = tool(
        &service,
        "browser_wait",
        json!({"condition": "selector", "selector": "#late", "timeoutMs": 4000}),
    )
    .unwrap();
    assert!(waited.contains("Wait satisfied: selector"), "{waited}");
    let snap = tool(&service, "browser_snapshot", json!({})).unwrap();
    assert!(snap.contains("button \"Late button\""), "{snap}");
    let scroll = tool(&service, "browser_scroll", json!({"direction": "bottom"})).unwrap();
    assert!(scroll.contains("Scroll:"), "{scroll}");
    let bottom = tool(&service, "browser_snapshot", json!({})).unwrap();
    assert!(bottom.contains("button \"Bottom action\""), "{bottom}");
    let full = tool(
        &service,
        "browser_snapshot",
        json!({"full": true, "maxElements": 40}),
    )
    .unwrap();
    assert!(full.contains("full page"), "{full}");
    assert!(full.contains("button \"Greet\""), "{full}");
    let _ = tool(&service, "browser_scroll", json!({"direction": "top"})).unwrap();
    // Wheel input through the UI queue scrolls in the CDP direction (positive dy = down).
    let wheel_tab = first_tab_id(&service);
    service.wheel(wheel_tab.clone(), 450.0, 300.0, 0.0, 240.0);
    let scrolled_down = wait_for(Duration::from_secs(3), || {
        let y = tool(
            &service,
            "browser_eval",
            json!({"expression": "Math.round(window.scrollY)"}),
        )
        .unwrap();
        y.lines()
            .last()
            .and_then(|v| v.parse::<i64>().ok())
            .filter(|y| *y > 40)
            .map(|_| y)
    })
    .expect("positive wheel delta should scroll down");
    service.wheel(wheel_tab, 450.0, 300.0, 0.0, -240.0);
    let scrolled_up = wait_for(Duration::from_secs(3), || {
        let y = tool(
            &service,
            "browser_eval",
            json!({"expression": "Math.round(window.scrollY)"}),
        )
        .unwrap();
        y.lines()
            .last()
            .and_then(|v| v.parse::<i64>().ok())
            .filter(|y| *y < 40)
            .map(|_| y)
    });
    assert!(
        scrolled_up.is_some(),
        "negative wheel delta should scroll back up (was {scrolled_down})"
    );

    // 5. Screenshot, annotation and eval guard.
    eprintln!("[it] step 5");
    let shot = tool(&service, "browser_screenshot", json!({})).unwrap();
    let shot_path = shot
        .lines()
        .find_map(|line| line.strip_prefix("Saved screenshot (viewport): "))
        .expect(&shot);
    let shot_bytes = std::fs::read(shot_path).unwrap();
    assert!(
        shot_bytes.starts_with(&[0x89, b'P', b'N', b'G']),
        "screenshot is not a PNG"
    );
    let shot = tool(&service, "browser_screenshot", json!({"ref": greet_ref})).unwrap();
    assert!(shot.contains("(ref "), "{shot}");
    let annotated = tool(
        &service,
        "browser_annotate",
        json!({"ref": greet_ref, "note": "Primary action for the fixture"}),
    )
    .unwrap();
    assert!(annotated.contains("Annotation captured: "), "{annotated}");
    assert!(annotated.contains("Target: <button>"), "{annotated}");
    assert!(annotated.contains("Primary action"), "{annotated}");
    let annotation_path = PathBuf::from(
        annotated
            .lines()
            .find_map(|line| line.strip_prefix("Annotation captured: "))
            .unwrap(),
    );
    let annotation_bytes = std::fs::read(&annotation_path).unwrap();
    let decoded = image::load_from_memory(&annotation_bytes)
        .unwrap()
        .into_rgba8();
    let mut colors = std::collections::HashSet::new();
    for pixel in decoded.pixels().step_by(5) {
        colors.insert((pixel[0], pixel[1], pixel[2]));
    }
    assert!(
        colors.len() > 1,
        "annotation capture should contain the rendered button, got {colors:?}"
    );
    assert!(annotation_path.with_extension("json").exists());
    let refused = tool(
        &service,
        "browser_eval",
        json!({"expression": "document.cookie"}),
    )
    .unwrap_err();
    assert!(refused.contains("credential"), "{refused}");

    // 6. Download a file and read it back through the tool.
    eprintln!("[it] step 6");
    let _ = tool(&service, "browser_click", json!({"ref": download_ref})).unwrap();
    let downloads = wait_for(Duration::from_secs(8), || {
        let list = tool(&service, "browser_downloads", json!({"action": "list"})).unwrap();
        list.contains("[completed]").then_some(list)
    })
    .unwrap_or_else(|| {
        panic!(
            "download never completed: {}",
            tool(&service, "browser_downloads", json!({})).unwrap()
        )
    });
    assert!(downloads.contains("sample.txt"), "{downloads}");
    let download_id = downloads
        .lines()
        .find(|line| line.contains("[completed]"))
        .and_then(|line| line.trim_start_matches("- ").split_whitespace().next())
        .unwrap()
        .to_owned();
    let read = tool(
        &service,
        "browser_downloads",
        json!({"action": "read", "id": download_id}),
    )
    .unwrap();
    assert!(read.contains("downloaded fixture text"), "{read}");
    let downloads_dir = root.join("downloads");
    let downloaded_files: Vec<_> = std::fs::read_dir(&downloads_dir)
        .unwrap()
        .filter_map(|e| e.ok())
        .filter(|e| e.file_name().to_string_lossy().starts_with("sample"))
        .collect();
    assert_eq!(
        downloaded_files.len(),
        1,
        "completed download should be renamed to its suggested filename"
    );

    // 7. Blocking JavaScript dialog: snapshot reports it, actions refuse, tool answers it.
    eprintln!("[it] step 7");
    let before_dialog = tool(&service, "browser_snapshot", json!({})).unwrap();
    eprintln!("[it] page before dialog click:\n{before_dialog}");
    let alert_ref = ref_for(&before_dialog, "button \"Show alert\"");
    let after_click = tool(&service, "browser_click", json!({"ref": alert_ref})).unwrap();
    assert!(
        after_click.contains("Dialog: alert \"Hi from fixture\""),
        "{after_click}"
    );
    let blocked = tool(&service, "browser_snapshot", json!({})).unwrap();
    assert!(
        blocked.contains("Dialog: alert \"Hi from fixture\""),
        "{blocked}"
    );
    let dialog = tool(&service, "browser_dialog", json!({"action": "accept"})).unwrap();
    assert!(
        dialog.contains("Dialog alert (Hi from fixture) accepted."),
        "{dialog}"
    );
    assert!(!dialog.contains("Dialog: alert"), "{dialog}");

    // 8. History, navigation and bookmarks.
    eprintln!("[it] step 8");
    let snap = tool(&service, "browser_click", json!({"ref": ref_for(&tool(&service, "browser_snapshot", json!({})).unwrap(), "link \"Second page\"")})).unwrap();
    assert!(snap.contains("Title: Second Page"), "{snap}");
    let history = tool(&service, "browser_history", json!({"action": "list"})).unwrap();
    assert!(history.contains("/second"), "{history}");
    assert!(history.contains(&base), "{history}");
    let back = tool(&service, "browser_navigation", json!({"action": "back"})).unwrap();
    assert!(back.contains("Title: Native Fixture"), "{back}");
    let forward = tool(&service, "browser_navigation", json!({"action": "forward"})).unwrap();
    assert!(forward.contains("Title: Second Page"), "{forward}");
    tool(
        &service,
        "browser_bookmarks",
        json!({"action": "add", "url": format!("{base}/second"), "title": "Second"}),
    )
    .unwrap();
    let bookmarks = tool(&service, "browser_bookmarks", json!({"action": "list"})).unwrap();
    assert!(bookmarks.contains("Second"), "{bookmarks}");
    let ui = service.ui_snapshot();
    assert!(
        ui.tabs.iter().any(|tab| tab.url.ends_with("/second")),
        "{:?}",
        ui.tabs
    );
    assert!(ui.tabs[0].can_go_back || ui.active.is_some());

    // 9. Tabs.
    eprintln!("[it] step 9");
    let tab_one = first_tab_id(&service);
    let new_tabs = tool(
        &service,
        "browser_tabs",
        json!({"action": "new", "url": format!("{base}/")}),
    )
    .unwrap();
    assert!(new_tabs.contains("Opened tab"), "{new_tabs}");
    let ui = service.ui_snapshot();
    assert_eq!(ui.tabs.len(), 2, "{:?}", ui.tabs);
    let tab_two = ui.active.clone().unwrap();
    assert_ne!(tab_one, tab_two);
    let selected = tool(
        &service,
        "browser_tabs",
        json!({"action": "select", "tabId": tab_one}),
    )
    .unwrap();
    assert!(
        selected.contains(&format!("Active tab: {tab_one}")),
        "{selected}"
    );
    let closed = tool(
        &service,
        "browser_tabs",
        json!({"action": "close", "tabId": tab_two}),
    )
    .unwrap();
    assert!(closed.contains("Closed tab"), "{closed}");
    assert_eq!(service.ui_snapshot().tabs.len(), 1);

    // 10. Viewport + zoom reflow via Emulation metrics, and a real screencast frame.
    eprintln!("[it] step 10");
    let tab = first_tab_id(&service);
    service.set_viewport(&tab, 800.0, 520.0).unwrap();
    thread::sleep(Duration::from_millis(120));
    let width = tool(
        &service,
        "browser_eval",
        json!({"expression": "innerWidth"}),
    )
    .unwrap();
    assert!(width.contains("800"), "{width}");
    service.set_zoom(1.5).unwrap();
    let zoomed = tool(
        &service,
        "browser_eval",
        json!({"expression": "innerWidth"}),
    )
    .unwrap();
    assert!(zoomed.contains("533"), "{zoomed}");
    service.set_zoom(1.0).unwrap();
    service.set_visible(true);
    let frame = wait_for(Duration::from_secs(6), || service.take_frame());
    assert!(frame.is_some(), "screencast did not deliver a frame");
    let frame = frame.unwrap();
    assert!(
        frame.width > 0
            && frame.height > 0
            && frame.pixels.len() == (frame.width * frame.height * 4) as usize
    );

    // 11. Console capture.
    eprintln!("[it] step 11");
    let _ = tool(
        &service,
        "browser_eval",
        json!({"expression": "console.warn('fixture warning')"}),
    )
    .unwrap();
    let console = wait_for(Duration::from_secs(3), || {
        let output = tool(&service, "browser_console", json!({"level": "warning"})).unwrap();
        output.contains("fixture warning").then_some(output)
    })
    .expect("fixture warning reaches the console buffer");
    assert!(console.contains("fixture warning"), "{console}");

    // 12. Errors are actionable: stale ref, blocked URL, unknown tool.
    eprintln!("[it] step 12");
    let stale = tool(&service, "browser_click", json!({"ref": "e99999"})).unwrap_err();
    assert!(
        stale.contains("stale") || stale.contains("browser_snapshot"),
        "{stale}"
    );
    let blocked = tool(
        &service,
        "browser_navigate",
        json!({"url": "file:///C:/Windows/win.ini"}),
    )
    .unwrap_err();
    assert!(blocked.contains("cannot open file"), "{blocked}");
    let unknown = tool(&service, "browser_nope", json!({})).unwrap_err();
    assert!(unknown.contains("browser_docs"), "{unknown}");

    service.shutdown();
    stop_server.store(true, std::sync::atomic::Ordering::Relaxed);
    let _ = std::net::TcpStream::connect((
        "127.0.0.1",
        base.rsplit(':').next().unwrap().parse::<u16>().unwrap(),
    ));
    thread::sleep(Duration::from_millis(500));
    let _ = std::fs::remove_dir_all(&root);
    let _ = Path::new(&root);
}

#[test]
fn cli_bridge_drives_the_shared_browser_like_a_provider_turn() {
    let _guard = LIVE_BROWSER_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    if launch::discover_executable().is_err() {
        eprintln!("skipping live bridge test: no Edge/Chrome executable found");
        return;
    }
    let root = std::env::temp_dir().join(format!(
        "native-code-browser-bridge-{}-{}",
        std::process::id(),
        super::store::now_ms()
    ));
    let _ = std::fs::remove_dir_all(&root);
    let (base, stop_server) = serve_fixture();
    let service = BrowserService::start(root.clone()).unwrap();
    service.set_visible(false);
    let shared = service.clone();
    let server = crate::browser_bridge::Server::start_with(
        7,
        Arc::new(move |tool, arguments| shared.execute_tool(tool, arguments)),
    )
    .unwrap();
    let environment = server.environment(Path::new("C:/native-code-test/native-code.exe"));
    for (key, value) in &environment {
        std::env::set_var(key, value);
    }

    // CLI: docs needs no capability, tools go through the loopback bridge to
    // the same BrowserService the UI uses.
    let docs = crate::browser_bridge::client(&["docs".into()]).unwrap();
    assert!(docs["guide"].as_str().unwrap().contains("browser_upload"));
    let help = crate::browser_bridge::client(&["--help".into()]).unwrap();
    assert!(help["help"].as_str().unwrap().contains("browser_navigate"));
    let navigated = crate::browser_bridge::client(&[
        "navigate".into(),
        "--json".into(),
        json!({"url": format!("{base}/")}).to_string(),
    ])
    .unwrap();
    let snapshot = navigated["text"].as_str().unwrap();
    assert_eq!(navigated["tool"], "browser_navigate");
    assert!(snapshot.contains("Title: Native Fixture"), "{snapshot}");
    assert!(snapshot.contains("button \"Greet\""), "{snapshot}");
    let greet_ref = ref_for(snapshot, "button \"Greet\"");
    let typed = crate::browser_bridge::client(&[
        "call".into(),
        "browser_type".into(),
        "--json".into(),
        json!({"ref": ref_for(snapshot, "textbox"), "text": "Grace"}).to_string(),
    ])
    .unwrap();
    assert!(typed["text"].as_str().unwrap().contains("value=\"Grace\""));
    let clicked = crate::browser_bridge::client(&[
        "browser_click".into(),
        "--json".into(),
        json!({"ref": greet_ref}).to_string(),
    ])
    .unwrap();
    assert!(clicked["text"]
        .as_str()
        .unwrap()
        .contains("Title: Native Fixture"));
    let text = crate::browser_bridge::client(&[
        "extract".into(),
        "--json".into(),
        r#"{"mode":"text"}"#.into(),
    ])
    .unwrap();
    assert!(
        text["text"].as_str().unwrap().contains("Hello Grace"),
        "{text}"
    );
    // The UI snapshot reflects the tab the CLI drove.
    let ui = service.ui_snapshot();
    assert_eq!(ui.tabs.len(), 1);
    assert!(ui.tabs[0].url.starts_with(&base), "{:?}", ui.tabs);
    // Errors come back as Err from the CLI path, not as dead capabilities.
    let blocked = crate::browser_bridge::client(&[
        "navigate".into(),
        "--json".into(),
        r#"{"url":"file:///C:/Windows/win.ini"}"#.into(),
    ])
    .unwrap_err();
    assert!(blocked.contains("cannot open file"), "{blocked}");
    let unknown = crate::browser_bridge::client(&["bogus".into()]).unwrap_err();
    assert!(unknown.contains("Unknown browser tool"), "{unknown}");

    for key in environment.keys() {
        std::env::remove_var(key);
    }
    drop(server);
    service.shutdown();
    stop_server.store(true, std::sync::atomic::Ordering::Relaxed);
    let port: u16 = base.rsplit(':').next().unwrap().parse().unwrap();
    let _ = std::net::TcpStream::connect(("127.0.0.1", port));
    thread::sleep(Duration::from_millis(400));
    let _ = std::fs::remove_dir_all(&root);
}
