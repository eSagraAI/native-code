//! Provider-owned compaction uses the same durable lifecycle as tool calls.
use super::*;

impl Protocol {
    pub(super) fn compaction(
        &mut self,
        id: Option<&str>,
        state: ToolState,
        events: &mut Vec<Event>,
    ) {
        // Any subsequent prose starts after the activity row, even when the
        // provider reuses the previous assistant message id.
        self.text_key = None;
        static SEQUENCE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let id = id
            .map(str::to_owned)
            .or_else(|| self.active_compaction.clone())
            .unwrap_or_else(|| {
                format!(
                    "native-compaction-{}-{}",
                    crate::time::now_ms(),
                    SEQUENCE.fetch_add(1, Ordering::Relaxed)
                )
            });
        if state == ToolState::Running {
            self.active_compaction = Some(id.clone());
        } else if self.active_compaction.as_deref() == Some(id.as_str()) {
            self.active_compaction = None;
        }
        let tool = self
            .tools
            .entry(id.clone())
            .or_insert_with(|| ToolCall::new(&id, "contextCompaction"));
        tool.state = state;
        tool.output = match tool.state {
            ToolState::Running => {
                "Summarizing the conversation to make room for the next response."
            }
            ToolState::Completed => "The conversation context has been compacted.",
            ToolState::Failed => "The provider could not compact the conversation context.",
            ToolState::Cancelled => "Context compaction was cancelled.",
        }
        .into();
        events.push(Event::Tool(tool.clone()));
    }
}

#[cfg(test)]
mod tests {
    use crate::agent::Settings;
    use crate::context::{Autocompact, CompactionDecision, CompactionPolicy, Usage};
    use crate::provider::{compact, run, supports_compact, Event, Kind, Request};
    use crate::tool::ToolState;
    use std::sync::{atomic::AtomicBool, Arc};

    /// Provider fake con el protocolo app-server de Codex: reporta una ventana
    /// casi llena en el turno normal y soporta thread/compact/start.
    const FIXTURE: &str = r#"import json, sys
def send(v):
    sys.stdout.write(json.dumps(v) + "\n")
    sys.stdout.flush()
for line in sys.stdin:
    v = json.loads(line)
    if v.get("id") == 1:
        send({"id": 1, "result": {}})
    elif v.get("id") == 2:
        send({"id": 2, "result": {"thread": {"id": "cmp-thread"}, "model": "m"}})
    elif v.get("id") == 3:
        if v.get("method") == "thread/compact/start":
            send({"method": "item/started", "params": {"item": {"id": "cmp-1", "type": "contextCompaction", "status": "inProgress"}}})
            send({"method": "thread/compacted", "params": {}})
            send({"method": "turn/completed", "params": {"turn": {"status": "completed"}}})
        else:
            send({"method": "thread/tokenUsage/updated", "params": {"tokenUsage": {"last": {"totalTokens": 90000, "inputTokens": 85000, "outputTokens": 5000, "cachedInputTokens": 80000}, "total": {"totalTokens": 90000}, "modelContextWindow": 100000}}})
            send({"method": "item/agentMessage/delta", "params": {"itemId": "a", "delta": "ok"}})
            send({"method": "turn/completed", "params": {"turn": {"status": "completed"}}})
"#;

    fn request(
        binary: std::path::PathBuf,
        cwd: &std::path::Path,
        provider_id: Option<&str>,
    ) -> Request {
        Request {
            kind: Kind::Codex,
            binary,
            cwd: cwd.to_path_buf(),
            prompt: "hello".into(),
            provider_id: provider_id.map(str::to_owned),
            model: None,
            settings: Settings::default(),
        }
    }

    /// Ciclo completo de autocompact con un provider de mentira: el turno
    /// reporta el uso, el motor decide compactar, la compactación nativa se
    /// ejecuta y la histéresis evita bucles cuando el uso no baja.
    #[test]
    fn autocompact_cycle_with_a_fake_provider() {
        let Some((_temp, binary)) = crate::provider::test_support::python_fixture(FIXTURE) else {
            eprintln!("sin Python: se omite");
            return;
        };
        let cwd = _temp.path();
        // 1. Turno normal: el provider reporta 90000/100000 (ratio 0.9).
        let mut context = Usage::default();
        let mut done = false;
        run(
            request(binary.clone(), cwd, None),
            Arc::new(AtomicBool::new(false)),
            |events| {
                for event in events {
                    match event {
                        Event::Context { used, window } => context.merge(used, window),
                        Event::Done => done = true,
                        _ => {}
                    }
                }
                Ok(())
            },
        )
        .unwrap();
        assert!(done);
        assert_eq!(context.ratio(), Some(0.9));

        // 2. El motor decide compactar (Codex soporta compactación nativa).
        let mut auto = Autocompact::new(CompactionPolicy {
            enter: 0.8,
            exit: 0.6,
            min_turns_between: 1,
            default_window: None,
        });
        assert!(supports_compact(Kind::Codex));
        assert_eq!(
            auto.observe(context, supports_compact(Kind::Codex)),
            CompactionDecision::Compact
        );

        // 3. La compactación nativa se ejecuta contra el provider fake.
        let mut states = Vec::new();
        let mut compact_done = false;
        compact(
            request(binary, cwd, Some("cmp-thread")),
            Arc::new(AtomicBool::new(false)),
            |events| {
                for event in events {
                    match event {
                        Event::Tool(tool) if tool.is_compaction() => states.push(tool.state),
                        Event::Done => compact_done = true,
                        _ => {}
                    }
                }
                Ok(())
            },
        )
        .unwrap();
        assert!(compact_done, "la compactación debe terminar el turno");
        assert_eq!(
            states,
            vec![ToolState::Running, ToolState::Completed],
            "la compactación nativa debe verse running y completed"
        );

        // 4. Histéresis tras el éxito: mientras el uso siga alto sin bajar de
        // exit, no se recompacta en bucle.
        auto.record_attempt(true);
        for _ in 0..5 {
            assert_eq!(
                auto.observe(
                    Usage {
                        used: 95_000,
                        window: Some(100_000)
                    },
                    true
                ),
                CompactionDecision::Wait
            );
        }
        // Cuando el uso baja de exit se rearma; si vuelve a subir, compactar
        // de nuevo es legítimo.
        assert_eq!(
            auto.observe(
                Usage {
                    used: 30_000,
                    window: Some(100_000)
                },
                true
            ),
            CompactionDecision::Wait
        );
        assert_eq!(
            auto.observe(
                Usage {
                    used: 95_000,
                    window: Some(100_000)
                },
                true
            ),
            CompactionDecision::Compact
        );
        // Un fallo espacia el reintento (backoff) en lugar de reintentar ya.
        auto.record_attempt(false);
        assert_eq!(
            auto.observe(
                Usage {
                    used: 95_000,
                    window: Some(100_000)
                },
                true
            ),
            CompactionDecision::Wait
        );
    }
}
