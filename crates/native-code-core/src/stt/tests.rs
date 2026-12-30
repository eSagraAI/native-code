use super::*;
use flate2::write::GzEncoder;
use flate2::Compression;
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::atomic::AtomicBool;
use std::time::Instant;

fn sine(freq: f32, rate: u32, seconds: f32) -> Vec<f32> {
    let n = (rate as f32 * seconds) as usize;
    (0..n)
        .map(|i| (std::f32::consts::TAU * freq * i as f32 / rate as f32).sin() * 0.8)
        .collect()
}

fn rms(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    (samples.iter().map(|s| s * s).sum::<f32>() / samples.len() as f32).sqrt()
}

fn zero_crossings(samples: &[f32]) -> usize {
    samples
        .windows(2)
        .filter(|w| (w[0] <= 0.0) != (w[1] <= 0.0))
        .count()
}

#[test]
fn resampler_48k_preserves_tone_and_rate() {
    let input = sine(1000.0, 48_000, 0.5);
    let mut resampler = Resampler::new(48_000, 16_000);
    let mut out = Vec::new();
    for chunk in input.chunks(1024) {
        resampler.push(chunk, &mut out);
    }
    resampler.finish(&mut out);
    let expected = input.len() / 3;
    assert!(
        (out.len() as i64 - expected as i64).abs() <= 2,
        "expected ~{expected} samples, got {}",
        out.len()
    );
    let middle = &out[800..out.len() - 800];
    let level = rms(middle);
    assert!(
        (level - 0.566).abs() < 0.03,
        "1 kHz tone level changed: {level}"
    );
    // 1 kHz over ~0.45 s has ~900 zero crossings.
    let crossings = zero_crossings(middle) as f32 / 2.0;
    let seconds = middle.len() as f32 / 16_000.0;
    let freq = crossings / seconds;
    assert!((freq - 1000.0).abs() < 40.0, "frequency drifted: {freq}");
}

#[test]
fn resampler_44k1_rejects_aliases_above_nyquist() {
    // 12 kHz at 44.1 kHz would alias to 4 kHz when naively resampled to 16 kHz.
    let input = sine(12_000.0, 44_100, 0.5);
    let out = resample_to_16k(&input, 44_100);
    let middle = &out[200..out.len() - 200];
    assert!(
        rms(middle) < 0.05,
        "alias not filtered, RMS={}",
        rms(middle)
    );

    let wanted = sine(1000.0, 44_100, 0.5);
    let out = resample_to_16k(&wanted, 44_100);
    let middle = &out[200..out.len() - 200];
    assert!(rms(middle) > 0.5, "wanted tone attenuated: {}", rms(middle));
}

#[test]
fn resampler_identity_passthrough() {
    let input = sine(440.0, 16_000, 0.1);
    let mut resampler = Resampler::new(16_000, 16_000);
    let mut out = Vec::new();
    resampler.push(&input, &mut out);
    resampler.finish(&mut out);
    assert_eq!(out, input);
}

fn wav_bytes(rate: u32, channels: u16, samples: &[f32]) -> Vec<u8> {
    let data: Vec<u8> = samples
        .iter()
        .flat_map(|s| ((s.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes())
        .collect();
    let mut out = Vec::new();
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data.len() as u32).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&channels.to_le_bytes());
    out.extend_from_slice(&rate.to_le_bytes());
    out.extend_from_slice(&(rate * channels as u32 * 2).to_le_bytes());
    out.extend_from_slice(&(channels * 2).to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&(data.len() as u32).to_le_bytes());
    out.extend_from_slice(&data);
    out
}

#[test]
fn wav_decode_downmixes_stereo_and_resamples() {
    let mono = sine(1000.0, 48_000, 0.2);
    let stereo: Vec<f32> = mono.iter().flat_map(|s| [*s, *s]).collect();
    let bytes = wav_bytes(48_000, 2, &stereo);
    let clip = decode_wav(&bytes).unwrap();
    assert_eq!(clip.sample_rate, 48_000);
    let expected_frames = (48_000.0 * 0.2) as usize;
    assert_eq!(clip.samples.len(), expected_frames);
    let resampled = resample_to_16k(&clip.samples, clip.sample_rate);
    assert!((resampled.len() as i64 - 3200).abs() <= 2);
    assert!(rms(&resampled[200..resampled.len() - 200]) > 0.4);
}

#[test]
fn words_text_respects_join_and_punctuation() {
    let word = |text: &str, join: bool| tinyasr::Word {
        text: text.into(),
        start: 0.0,
        end: 0.0,
        join,
    };
    let words = vec![
        word("Hello", false),
        word(",", true),
        word("world", false),
        word("!", true),
        word("\n", true),
        word("Next", false),
        word("line", false),
    ];
    assert_eq!(words_text(&words), "Hello, world!\nNext line");
    assert_eq!(words_text(&[]), "");
}

#[test]
fn language_resolution_matches_model_variants() {
    let langs: Vec<String> = ["en", "es-it", "zh-Hans", "uz-Latn"]
        .into_iter()
        .map(String::from)
        .collect();
    assert_eq!(resolve_language(&langs, "EN").as_deref(), Some("en"));
    assert_eq!(resolve_language(&langs, "es").as_deref(), Some("es-it"));
    assert_eq!(resolve_language(&langs, "zh").as_deref(), Some("zh-Hans"));
    assert_eq!(
        resolve_language(&langs, "uz_Cyrl").as_deref(),
        Some("uz-Latn")
    );
    assert_eq!(resolve_language(&langs, "auto"), None);
    assert_eq!(fallback_language(&langs, Some("zh")), "zh-Hans");
    assert_eq!(fallback_language(&["fr".into(), "de".into()], None), "fr");
}

fn gzip(data: &[u8]) -> Vec<u8> {
    let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(data).unwrap();
    encoder.finish().unwrap()
}

fn sha_hex(data: &[u8]) -> String {
    hex(&Sha256::digest(data))
}

/// Serves `requests` HTTP responses: the first with `first_status`, the rest
/// `200 OK` with `payload`. Returns the URL and the server join handle.
fn serve(
    payload: Vec<u8>,
    first_status: &'static str,
    requests: usize,
) -> (String, std::thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let handle = std::thread::spawn(move || {
        for i in 0..requests {
            let (mut stream, _) = listener.accept().unwrap();
            let mut buf = [0u8; 2048];
            let _ = stream.read(&mut buf);
            let (status, body) = if i == 0 && first_status != "200 OK" {
                (first_status, b"error".to_vec())
            } else {
                ("200 OK", payload.clone())
            };
            let header = format!(
                "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            let _ = stream.write_all(header.as_bytes());
            let _ = stream.write_all(&body);
        }
    });
    (format!("http://{addr}/model.gz"), handle)
}

#[test]
fn download_verifies_checksum_unpacks_and_reports_progress() {
    let dir = tempfile::tempdir().unwrap();
    let paths = SttPaths::new(dir.path());
    let plain = b"tinyasr model payload".repeat(4000);
    let gz = gzip(&plain);
    let (url, server) = serve(gz.clone(), "200 OK", 1);
    let cancel = AtomicBool::new(false);
    let mut progress = Vec::new();
    let mut record = |p: DownloadProgress| progress.push(p);
    install_from_url(
        &paths,
        "test",
        "Test model",
        "test.tzf",
        &url,
        &sha_hex(&gz),
        Some(&sha_hex(&plain)),
        Some(gz.len() as u64),
        &mut record,
        &cancel,
    )
    .unwrap();
    server.join().unwrap();
    let installed = std::fs::read(paths.shared_file_path("test.tzf")).unwrap();
    assert_eq!(installed, plain);
    assert!(!progress.is_empty());
    let last = progress.last().unwrap();
    assert_eq!(last.downloaded, gz.len() as u64);
    assert_eq!(last.total, gz.len() as u64);
    assert!(progress
        .windows(2)
        .all(|w| w[0].downloaded <= w[1].downloaded));
}

#[test]
fn download_rejects_wrong_checksum_without_installing() {
    let dir = tempfile::tempdir().unwrap();
    let paths = SttPaths::new(dir.path());
    let plain = b"expected model bytes".repeat(100);
    let gz = gzip(&plain);
    let (url, server) = serve(gz.clone(), "200 OK", 1);
    let cancel = AtomicBool::new(false);
    let mut progress = |_| {};
    let error = install_from_url(
        &paths,
        "test",
        "Test model",
        "test.tzf",
        &url,
        &"0".repeat(64),
        Some(&sha_hex(&plain)),
        Some(gz.len() as u64),
        &mut progress,
        &cancel,
    )
    .unwrap_err();
    server.join().unwrap();
    assert!(matches!(error, SttError::Checksum { .. }), "{error:?}");
    assert!(!paths.shared_file_path("test.tzf").exists());
    let leftovers: Vec<_> = std::fs::read_dir(paths.models_dir())
        .unwrap()
        .filter_map(|e| e.ok())
        .filter(|e| e.file_name().to_string_lossy().contains(".part"))
        .collect();
    assert!(leftovers.is_empty(), "temporary files left behind");
}

#[test]
fn download_retries_transient_http_errors() {
    let dir = tempfile::tempdir().unwrap();
    let paths = SttPaths::new(dir.path());
    let plain = b"recovers after one 500".repeat(500);
    let gz = gzip(&plain);
    let (url, server) = serve(gz.clone(), "500 Internal Server Error", 2);
    let cancel = AtomicBool::new(false);
    let mut progress = |_| {};
    install_from_url(
        &paths,
        "test",
        "Test model",
        "retry.tzf",
        &url,
        &sha_hex(&gz),
        None,
        Some(gz.len() as u64),
        &mut progress,
        &cancel,
    )
    .unwrap();
    server.join().unwrap();
    assert_eq!(
        std::fs::read(paths.shared_file_path("retry.tzf")).unwrap(),
        plain
    );
}

#[test]
fn download_cancel_aborts() {
    let dir = tempfile::tempdir().unwrap();
    let paths = SttPaths::new(dir.path());
    let cancel = AtomicBool::new(true);
    let mut progress = |_| {};
    let error = install_from_url(
        &paths,
        "test",
        "Test model",
        "cancelled.tzf",
        "http://127.0.0.1:9/never",
        &"0".repeat(64),
        None,
        None,
        &mut progress,
        &cancel,
    )
    .unwrap_err();
    assert_eq!(error, SttError::Cancelled);
}

#[test]
fn status_and_delete_cover_packs_and_shared_files() {
    let dir = tempfile::tempdir().unwrap();
    let paths = SttPaths::new(dir.path());
    std::fs::create_dir_all(paths.models_dir()).unwrap();
    let pack = catalog::default_pack();
    std::fs::write(paths.pack_path(pack), b"pack").unwrap();
    let vad = &catalog::SHARED[0];
    std::fs::write(paths.shared_path(vad), b"vad").unwrap();
    let snapshot = status(&paths);
    assert!(snapshot.pack_installed(DEFAULT_PACK));
    assert!(!snapshot.pack_installed("fr-de"));
    assert_eq!(snapshot.total_bytes, 7);
    delete_pack(&paths, DEFAULT_PACK).unwrap();
    assert!(!status(&paths).pack_installed(DEFAULT_PACK));
    delete_shared(&paths, vad.id).unwrap();
    assert!(!status(&paths).shared[0].installed);
    std::fs::write(paths.pack_path(pack), b"pack").unwrap();
    delete_all(&paths).unwrap();
    assert_eq!(status(&paths).total_bytes, 0);
}

#[test]
fn missing_models_lists_pack_and_shared_components() {
    let dir = tempfile::tempdir().unwrap();
    let paths = SttPaths::new(dir.path());
    let missing = missing_models(&paths, DEFAULT_PACK);
    assert_eq!(missing.len(), 3, "{missing:?}");
    std::fs::create_dir_all(paths.models_dir()).unwrap();
    std::fs::write(paths.pack_path(catalog::default_pack()), b"x").unwrap();
    for shared in catalog::SHARED.iter().filter(|s| s.required) {
        std::fs::write(paths.shared_path(shared), b"x").unwrap();
    }
    assert!(missing_models(&paths, DEFAULT_PACK).is_empty());
}

/// Real TinyASR pipeline test (opt-in): set `NATIVE_CODE_STT_TEST_DATA` to a
/// data dir containing `stt/models/{en-es-it-pt.tzf,silero_vad.onnx,tinylid.bin}`
/// and `NATIVE_CODE_STT_TEST_WAV` to a speech WAV file.
#[test]
#[ignore = "needs downloaded TinyASR models and a speech WAV (NATIVE_CODE_STT_TEST_DATA / _WAV)"]
fn transcribe_wav_with_real_models() {
    let data = std::env::var("NATIVE_CODE_STT_TEST_DATA").expect("NATIVE_CODE_STT_TEST_DATA");
    let wav = std::env::var("NATIVE_CODE_STT_TEST_WAV").expect("NATIVE_CODE_STT_TEST_WAV");
    let paths = SttPaths::new(data);
    let started = Instant::now();
    let result = transcribe_wav(
        &paths,
        DEFAULT_PACK,
        None,
        Some("en"),
        default_threads(),
        Path::new(&wav),
    )
    .expect("transcription");
    println!(
        "text={:?} language={} duration={:.2}s elapsed={}ms total={}ms",
        result.text,
        result.language,
        result.duration_s,
        result.elapsed_ms,
        started.elapsed().as_millis()
    );
    assert!(!result.text.trim().is_empty());
    assert_eq!(result.language, "en");
}

/// Real streaming pass (opt-in), same `push_chunk` helper the worker uses.
#[test]
#[ignore = "needs downloaded TinyASR models and a speech WAV (NATIVE_CODE_STT_TEST_DATA / _WAV)"]
fn live_session_streams_partials_and_final_from_wav() {
    let data = std::env::var("NATIVE_CODE_STT_TEST_DATA").expect("NATIVE_CODE_STT_TEST_DATA");
    let wav = std::env::var("NATIVE_CODE_STT_TEST_WAV").expect("NATIVE_CODE_STT_TEST_WAV");
    let paths = SttPaths::new(data);
    let loaded = load_models(&paths, DEFAULT_PACK, default_threads()).expect("models");
    let samples = load_wav_16k(Path::new(&wav)).expect("wav");
    let options = tinyasr::Options {
        start_lang: "en".into(),
        ..Default::default()
    };
    let mut session = tinyasr::Session::new(&loaded.models, &["en"], options);
    let (tx, rx) = async_channel::unbounded();
    let mut committed = Vec::new();
    let mut partial = Vec::new();
    let mut last_partial = String::new();
    let started = Instant::now();
    let mut eou = false;
    for chunk in samples.chunks(1600) {
        eou |= push_chunk(
            &mut session,
            chunk,
            &mut committed,
            &mut partial,
            &mut last_partial,
            &tx,
        );
        if eou {
            break;
        }
    }
    let events = session.finish();
    let _ = apply_events(events, &mut committed, &mut partial);
    let mut partials = 0;
    while let Ok(event) = rx.try_recv() {
        if matches!(event, DictationEvent::Partial(_)) {
            partials += 1;
        }
    }
    let text = words_text(&committed);
    println!(
        "text={text:?} partials={partials} eou={eou} elapsed={}ms",
        started.elapsed().as_millis()
    );
    assert!(partials > 0, "live streaming emitted no partials");
    assert!(
        text.to_lowercase().contains("speech recognition"),
        "unexpected transcript: {text:?}"
    );
}
