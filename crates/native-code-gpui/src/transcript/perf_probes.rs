//! Probes acotados del parseo/render incremental del transcript. Imprimen
//! tiempos con `--nocapture` para comparar antes/después de una optimización.
//!
//! ```sh
//! cargo test --locked -p native-code-gpui --profile native-dev \
//!   -- transcript::perf_probes --nocapture
//! ```
use super::*;
use crate::markdown_model::{Block, InlineRun, MarkdownParser};
use gpui::{TestAppContext, WindowBounds, WindowOptions, point};
use std::time::Instant;

fn streaming_markdown(with_fence: bool) -> String {
    let mut text = String::new();
    for i in 0..24 {
        text.push_str(&format!(
            "Paragraph {i}: the streaming answer keeps **formatting** and `inline code` while tokens arrive.\n\n"
        ));
        if with_fence && i == 6 {
            text.push_str("```rust\nfn main() {\n    println!(\"hello\");\n}\n```\n\n");
        }
    }
    text.push_str("Closing paragraph with an open **emphasis");
    text
}

fn large_fenced_document() -> String {
    let mut text = String::new();
    for i in 0..60 {
        text.push_str(&format!(
            "Section {i}: streamed explanation with **emphasis**, `inline code` and a [reference](https://example.com/{i}).\n\n"
        ));
        if i % 20 == 5 {
            text.push_str(
                "```rust\nfn streamed() -> usize {\n    let value = 42;\n    value + 1\n}\n```\n\n",
            );
        }
    }
    text
}

fn long_paragraph() -> String {
    let mut text = String::from("Summary based on the chart. ");
    let sentence =
        "More streamed prose arrives with **bold** text and a [link](https://example.com). ";
    for _ in 0..160 {
        text.push_str(sentence);
    }
    text
}

fn parse_stream(label: &str, text: &str, step: usize) -> (f64, usize) {
    let mut parser = MarkdownParser::new();
    let mut deltas = 0usize;
    let mut set_ms = 0.0f64;
    let mut display_ms = 0.0f64;
    let started = Instant::now();
    for end in (step..=text.len()).step_by(step) {
        let mut end = end;
        while !text.is_char_boundary(end) {
            end += 1;
        }
        let slice = &text[..end.min(text.len())];
        let phase = Instant::now();
        parser.set_text(slice);
        set_ms += phase.elapsed().as_secs_f64() * 1e3;
        let phase = Instant::now();
        let tree = parser.display_tree();
        display_ms += phase.elapsed().as_secs_f64() * 1e3;
        std::hint::black_box(tree.blocks.len());
        deltas += 1;
        if end >= text.len() {
            break;
        }
    }
    let elapsed = started.elapsed().as_secs_f64() * 1e3;
    println!(
        "PROBE markdown_stream({label}, {} bytes): {elapsed:.2} ms total, {:.1} us/delta, set={set_ms:.2} ms display={display_ms:.2} ms ({} deltas)",
        text.len(),
        elapsed * 1e3 / deltas.max(1) as f64,
        deltas
    );
    (elapsed, deltas)
}

#[test]
fn probe_markdown_streaming_parser() {
    let plain = streaming_markdown(false);
    let fenced = streaming_markdown(true);
    let single = long_paragraph();
    let large = large_fenced_document();
    // Warm the allocator before timing.
    let _ = parse_stream("warm", &plain[..2048], 16);
    let (plain_ms, _) = parse_stream("paragraphs", &plain, 16);
    let (fenced_ms, _) = parse_stream("paragraphs+fence", &fenced, 16);
    let (single_ms, _) = parse_stream("single-paragraph", &single, 16);
    let (large_ms, _) = parse_stream("large-fenced", &large, 16);
    assert!(
        plain_ms + fenced_ms + single_ms + large_ms < 15_000.,
        "streaming parse too slow"
    );
}

fn source_with_visuals(rows: usize) -> Vec<Row> {
    let mut source = Vec::with_capacity(rows + 6);
    for i in 0..rows {
        let role = if i % 2 == 0 { "user" } else { "assistant" };
        source.push(Row {
            role: role.into(),
            text: format!(
                "History row {i}: a realistic saved message with enough text to make scans non-trivial, including `code` and a [link](https://example.com/{i})."
            ),
            first: true,
            sent_at: None,
        });
    }
    for v in 0..4 {
        let document = native_code_core::visual::VisualDocument {
            id: format!("visual-{v}"),
            title: format!("Chart {v}"),
            source: format!("return () => visual.text('ready {v}');"),
            removed: false,
        };
        source.push(Row {
            role: "visual".into(),
            text: serde_json::to_string(&document).unwrap(),
            first: true,
            sent_at: None,
        });
    }
    source.push(Row {
        role: "user".into(),
        text: "Show the chart and summarize".into(),
        first: true,
        sent_at: None,
    });
    source.push(Row {
        role: "assistant".into(),
        text: "Summary based on ![chart](visual:visual-0).".into(),
        first: true,
        sent_at: None,
    });
    source
}

#[test]
fn probe_markdown_rows_rebuild() {
    let block = Block::Paragraph {
        runs: vec![InlineRun {
            text: long_paragraph(),
            style: Default::default(),
        }],
    };
    for _ in 0..4 {
        let rows = crate::markdown::rows(&block);
        let words: usize = rows.iter().map(crate::markdown::word_count).sum();
        std::hint::black_box((rows.len(), words));
    }
    let iterations = 100u32;
    let started = Instant::now();
    for _ in 0..iterations {
        let rows = crate::markdown::rows(&block);
        let words: usize = rows.iter().map(crate::markdown::word_count).sum();
        std::hint::black_box((rows.len(), words));
    }
    let per_call = started.elapsed().as_secs_f64() * 1e6 / f64::from(iterations);
    println!(
        "PROBE markdown::rows+word_count({} bytes paragraph): {per_call:.1} us/llamada",
        block_text_len(&block)
    );
}

fn block_text_len(block: &Block) -> usize {
    match block {
        Block::Paragraph { runs } => runs.iter().map(|run| run.text.len()).sum(),
        _ => 0,
    }
}

#[test]
fn probe_visual_scans() {
    let source = source_with_visuals(4000);
    let marker = "See ![chart](visual:visual-0) for details. ";
    let big_text = marker.repeat(800);
    let iterations = 200u32;
    let started = Instant::now();
    for _ in 0..iterations {
        std::hint::black_box(visuals::latest_publications(&source));
    }
    let per_latest = started.elapsed().as_secs_f64() * 1e6 / f64::from(iterations);
    let mut placed = HashSet::new();
    let started = Instant::now();
    for _ in 0..iterations {
        placed.clear();
        visuals::placements(&big_text, &mut placed);
    }
    let per_placements = started.elapsed().as_secs_f64() * 1e6 / f64::from(iterations);
    println!(
        "PROBE visuals::latest_publications(4004 filas, 4 visuals): {per_latest:.1} us/llamada"
    );
    println!(
        "PROBE visuals::placements({} bytes, 800 marcadores): {per_placements:.1} us/llamada",
        big_text.len()
    );
    assert_eq!(placed.len(), 1);
}

#[gpui::test]
fn probe_transcript_patch_streaming(cx: &mut TestAppContext) {
    // Baseline cost of entering the GPUI update loop itself (no view work).
    let empty_started = Instant::now();
    for _ in 0..200 {
        cx.update(|_| {});
    }
    println!(
        "DIAG gpui::update noop: {:.2} us/llamada",
        empty_started.elapsed().as_secs_f64() * 1e6 / 200.
    );
    let window = cx.update(|cx| {
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                    point(px(0.), px(0.)),
                    size(px(900.), px(600.)),
                ))),
                ..Default::default()
            },
            move |_, cx| cx.new(|_| TranscriptView::new()),
        )
        .unwrap()
    });
    let source = source_with_visuals(3000);
    let last = source.len() - 1;
    window
        .update(cx, |view, _, cx| {
            view.patch(0, source, cx);
            view.visible = false;
            view.streaming(true, cx);
        })
        .unwrap();
    let mut text = String::from("Summary based on ![chart](visual:visual-0).");
    let delta =
        " More streamed prose arrives with **bold** text and a [link](https://example.com).";
    let deltas = 200u32;
    let started = Instant::now();
    for _ in 0..deltas {
        text.push_str(delta);
        let row = Row {
            role: "assistant".into(),
            text: text.clone(),
            first: true,
            sent_at: None,
        };
        window
            .update(cx, |view, _, cx| view.patch(last, vec![row], cx))
            .unwrap();
    }
    let elapsed = started.elapsed();
    println!(
        "PROBE transcript::patch(delta={} bytes, 3000 filas + 4 visuals): {:.2} ms/actualización ({:.1} ms total, {} deltas)",
        delta.len(),
        elapsed.as_secs_f64() * 1e3 / f64::from(deltas),
        elapsed.as_secs_f64() * 1e3,
        deltas
    );
    assert!(elapsed.as_secs_f64() < 10.);
    let rebuild_started = Instant::now();
    for _ in 0..deltas {
        window
            .update(cx, |view, _, cx| view.rebuild(last, cx))
            .unwrap();
    }
    println!(
        "DIAG transcript::rebuild_only(3000 filas): {:.2} ms/actualización",
        rebuild_started.elapsed().as_secs_f64() * 1e3 / f64::from(deltas)
    );
    window
        .update(cx, |view, _, cx| {
            use std::collections::HashSet;
            let scan_started = Instant::now();
            for _ in 0..deltas {
                let phases: HashSet<usize> = view
                    .rows
                    .iter()
                    .filter_map(|row| match row.body {
                        Body::Phase { group, .. } => Some(group),
                        _ => None,
                    })
                    .collect();
                std::hint::black_box(phases.len());
            }
            println!(
                "DIAG scan windowed_phases(3000 filas): {:.1} us/llamada",
                scan_started.elapsed().as_secs_f64() * 1e6 / f64::from(deltas)
            );
            let scan_started = Instant::now();
            for _ in 0..deltas {
                let mut first = HashMap::new();
                for (ix, row) in view.rows.iter().enumerate() {
                    first.entry(row.message).or_insert(ix);
                }
                std::hint::black_box(first.len());
            }
            println!(
                "DIAG index_messages full(3000 filas): {:.1} us/llamada",
                scan_started.elapsed().as_secs_f64() * 1e6 / f64::from(deltas)
            );
            let scan_started = Instant::now();
            for _ in 0..deltas {
                let found = view.rows.iter().any(|row| {
                    view.messages
                        .get(row.message)
                        .is_some_and(|message| message.turn == 0)
                        && matches!(row.body, Body::Tool { .. })
                });
                std::hint::black_box(found);
            }
            println!(
                "DIAG agent_scan(3000 filas): {:.1} us/llamada",
                scan_started.elapsed().as_secs_f64() * 1e6 / f64::from(deltas)
            );
            view.sync_activity_panels(cx);
            let scan_started = Instant::now();
            for _ in 0..deltas {
                view.sync_activity_panels(cx);
            }
            println!(
                "DIAG sync_activity_panels: {:.1} us/llamada",
                scan_started.elapsed().as_secs_f64() * 1e6 / f64::from(deltas)
            );
        })
        .unwrap();
    let notify_started = Instant::now();
    for _ in 0..deltas {
        window.update(cx, |_view, _, cx| cx.notify()).unwrap();
    }
    println!(
        "DIAG notify_only: {:.1} us/llamada",
        notify_started.elapsed().as_secs_f64() * 1e6 / f64::from(deltas)
    );
    let rebuild_started = Instant::now();
    for _ in 0..deltas {
        window
            .update(cx, |view, _, cx| view.rebuild_rows(last, cx))
            .unwrap();
    }
    println!(
        "DIAG rebuild_rows_only(3000 filas): {:.2} ms/actualización",
        rebuild_started.elapsed().as_secs_f64() * 1e3 / f64::from(deltas)
    );
    let remeasure_started = Instant::now();
    window
        .update(cx, |view, _, _| {
            for _ in 0..deltas {
                let footer = view.footer_ix();
                view.list.remeasure_items(footer..footer + 1);
            }
        })
        .unwrap();
    println!(
        "DIAG remeasure_footer: {:.1} us/llamada",
        remeasure_started.elapsed().as_secs_f64() * 1e6 / f64::from(deltas)
    );
}

#[test]
fn probe_placements_only_when_absent() {
    // Pure helper check used while sizing the incremental hint.
    let text = "plain prose without any visual marker ".repeat(2000);
    let mut placed = HashSet::new();
    let started = Instant::now();
    for _ in 0..100 {
        visuals::placements(&text, &mut placed);
    }
    let per_call = started.elapsed().as_secs_f64() * 1e6 / 100.;
    println!(
        "PROBE visuals::placements({} bytes, sin marcadores): {per_call:.1} us/llamada",
        text.len()
    );
    assert!(placed.is_empty());
}
