//! Context-window accounting, matching sessions/model/contextUsage.ts.
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Usage {
    pub used: u64,
    pub window: Option<u64>,
}
impl Usage {
    pub fn ratio(self) -> Option<f32> {
        self.window
            .filter(|w| *w > 0)
            .map(|w| (self.used as f64 / w as f64).min(1.) as f32)
    }
    pub fn merge(&mut self, used: Option<u64>, window: Option<u64>) {
        if let Some(used) = used {
            self.used = used;
        }
        if let Some(window) = window.filter(|w| *w > 0) {
            self.window = Some(window);
        }
    }
}

pub fn claude_used(usage: &Value) -> Option<u64> {
    let used = [
        "input_tokens",
        "cache_creation_input_tokens",
        "cache_read_input_tokens",
        "output_tokens",
    ]
    .iter()
    .map(|key| usage[key].as_u64().unwrap_or(0))
    .sum();
    (used > 0).then_some(used)
}

/// Estimación de tokens cuando el proveedor no reporta uso.
///
/// ASCII prose stays at the classic ~4 characters per token (ceiling), so
/// existing budgets and tests keep their calibration. Non-ASCII characters
/// (CJK, emoji, accented identifiers) usually tokenize at 1–2 characters per
/// token, and dense code/punctuation costs more than prose, so both add a
/// bounded surcharge instead of undercounting by up to 4x.
pub fn estimate_tokens(text: &str) -> u64 {
    let mut chars = 0u64;
    let mut non_ascii = 0u64;
    let mut dense = 0u64;
    for ch in text.chars() {
        chars += 1;
        if !ch.is_ascii() {
            non_ascii += 1;
        } else if matches!(ch, '{' | '}' | '<' | '>' | '`' | '\\' | '|' | '#') {
            dense += 1;
        }
    }
    let base = chars.div_ceil(4);
    let unicode = non_ascii.div_ceil(2);
    let code = dense.div_ceil(6);
    base.saturating_add(unicode).saturating_add(code)
}

/// Qué hacer con la ventana de contexto antes del siguiente turno.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CompactionDecision {
    /// La ventana está cómoda: seguir con normalidad.
    Wait,
    /// Compactar con la compactación nativa del proveedor (si la soporta).
    Compact,
    /// Rotar el contexto del proveedor: sesión nueva con un brief del historial.
    Rotate,
}

/// Umbrales de compactación automática. `enter` dispara la compactación al
/// llegar al ratio usado/ventana; `exit` es la histéresis: solo se rearma por
/// debajo de él, para no compactar en bucle cuando el uso no baja.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CompactionPolicy {
    pub enter: f32,
    pub exit: f32,
    /// Turnos mínimos entre dos intentos de compactación.
    pub min_turns_between: u32,
    /// Ventana conservadora cuando el proveedor nunca reportó la suya.
    pub default_window: Option<u64>,
}

impl Default for CompactionPolicy {
    fn default() -> Self {
        Self {
            enter: 0.8,
            exit: 0.6,
            min_turns_between: 2,
            default_window: None,
        }
    }
}

impl CompactionPolicy {
    /// Política por proveedor: umbrales dentro del 70-85% real de la ventana y
    /// una ventana por defecto conservadora (modelos actuales son >= 128k).
    pub fn for_kind(kind: crate::provider::Kind) -> Self {
        use crate::provider::Kind;
        let (enter, default_window) = match kind {
            Kind::Claude => (0.80, 200_000),
            Kind::Codex => (0.85, 128_000),
            _ => (0.80, 128_000),
        };
        Self {
            enter,
            default_window: Some(default_window),
            ..Default::default()
        }
    }
}

/// Máquina de estados de la compactación automática, pura y persistible.
///
/// Histéresis en dos niveles: `armed` solo se rearma cuando el ratio baja de
/// `exit`, y los fallos espacian los reintentos (`consecutive_failures`).
/// Así una compactación que no rebaja el uso no entra en bucle.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Autocompact {
    pub policy: CompactionPolicy,
    armed: bool,
    turns_since_attempt: u32,
    consecutive_failures: u32,
}

/// Tope del backoff: como mucho 4 fallos consecutivos espacian los reintentos.
const MAX_BACKOFF: u32 = 4;

impl Autocompact {
    pub fn new(policy: CompactionPolicy) -> Self {
        Self {
            policy,
            armed: true,
            ..Default::default()
        }
    }

    /// Ratio observado, con la ventana por defecto como respaldo cuando el
    /// proveedor no reportó la suya.
    fn ratio(&self, usage: Usage) -> Option<f32> {
        usage.ratio().or_else(|| {
            self.policy
                .default_window
                .filter(|w| *w > 0)
                .map(|w| (usage.used as f64 / w as f64).min(1.) as f32)
        })
    }

    /// Observa el uso al cierre de un turno y decide qué hacer antes del
    /// siguiente. `native_compact` indica si el proveedor soporta compactar.
    pub fn observe(&mut self, usage: Usage, native_compact: bool) -> CompactionDecision {
        self.turns_since_attempt = self.turns_since_attempt.saturating_add(1);
        let Some(ratio) = self.ratio(usage) else {
            return CompactionDecision::Wait;
        };
        if ratio < self.policy.exit {
            self.armed = true;
        }
        if !self.armed || ratio < self.policy.enter {
            return CompactionDecision::Wait;
        }
        let gap = self
            .policy
            .min_turns_between
            .saturating_add(self.consecutive_failures.saturating_mul(2));
        if self.turns_since_attempt < gap {
            return CompactionDecision::Wait;
        }
        self.armed = false;
        if native_compact {
            CompactionDecision::Compact
        } else {
            CompactionDecision::Rotate
        }
    }

    /// Registra el resultado del intento para la histéresis y el backoff.
    /// En éxito no se rearma hasta ver el ratio por debajo de `exit`; en fallo
    /// se rearma con un gap creciente, nunca en bucle.
    pub fn record_attempt(&mut self, succeeded: bool) {
        self.turns_since_attempt = 0;
        if succeeded {
            self.consecutive_failures = 0;
        } else {
            self.consecutive_failures = (self.consecutive_failures + 1).min(MAX_BACKOFF);
            self.armed = true;
        }
    }
}

pub fn format_tokens(count: u64) -> String {
    let (value, suffix) = if count >= 1_000_000 {
        (count as f64 / 1_000_000., "M")
    } else if count >= 1000 {
        (count as f64 / 1000., "K")
    } else {
        return count.to_string();
    };
    if value < 10. {
        format!(
            "{}{suffix}",
            format!("{value:.1}")
                .trim_end_matches('0')
                .trim_end_matches('.')
        )
    } else {
        format!("{value:.0}{suffix}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn usage(used: u64, window: u64) -> Usage {
        Usage {
            used,
            window: Some(window),
        }
    }

    #[test]
    fn estimate_tokens_rounds_up_at_four_chars_per_token() {
        assert_eq!(estimate_tokens(""), 0);
        assert_eq!(estimate_tokens("abcd"), 1);
        assert_eq!(estimate_tokens("abcde"), 2);
        assert_eq!(estimate_tokens(&"x".repeat(4000)), 1000);
    }

    #[test]
    fn estimate_tokens_counts_unicode_and_dense_code_without_regressing_ascii_prose() {
        let prose = "The quick brown fox jumps over the lazy dog while reviewing the patch.";
        assert_eq!(
            estimate_tokens(prose),
            (prose.chars().count() as u64).div_ceil(4)
        );
        // Eight CJK characters cost more than two tokens.
        assert!(estimate_tokens("关于上下文节省的测试文本") >= 5);
        // Dense JSON keys/punctuation cost more than plain prose of equal length.
        let dense = r#"{"a":{"b":1},"c":{"d":2},"e":{"f":3},"g":{"h":4}}"#;
        assert!(
            estimate_tokens(dense) > (dense.chars().count() as u64).div_ceil(4),
            "dense code must not be underestimated"
        );
    }

    #[test]
    fn triggers_at_enter_and_rotates_when_no_native_compact() {
        let mut auto = Autocompact::new(CompactionPolicy::for_kind(crate::provider::Kind::Claude));
        // Por debajo del umbral no hace nada.
        assert_eq!(
            auto.observe(usage(79_000, 100_000), true),
            CompactionDecision::Wait
        );
        // Justo en el umbral dispara; con compactación nativa, Compact.
        assert_eq!(
            auto.observe(usage(80_000, 100_000), true),
            CompactionDecision::Compact
        );
        // Sin compactación nativa, Rotate.
        let mut auto = Autocompact::new(CompactionPolicy::for_kind(crate::provider::Kind::Claude));
        auto.observe(usage(79_000, 100_000), false);
        assert_eq!(
            auto.observe(usage(90_000, 100_000), false),
            CompactionDecision::Rotate
        );
    }

    #[test]
    fn hysteresis_prevents_compaction_loops() {
        let mut auto = Autocompact::new(CompactionPolicy {
            min_turns_between: 1,
            ..CompactionPolicy::for_kind(crate::provider::Kind::Codex)
        });
        assert_eq!(
            auto.observe(usage(90_000, 100_000), true),
            CompactionDecision::Compact
        );
        auto.record_attempt(true);
        // El proveedor sigue reportando uso alto (la compactación no rebajó):
        // armed queda en false y no se recompacta en bucle.
        for _ in 0..10 {
            assert_eq!(
                auto.observe(usage(90_000, 100_000), true),
                CompactionDecision::Wait
            );
        }
        // Cuando el uso baja de exit, se rearma.
        assert_eq!(
            auto.observe(usage(50_000, 100_000), true),
            CompactionDecision::Wait
        );
        assert_eq!(
            auto.observe(usage(90_000, 100_000), true),
            CompactionDecision::Compact
        );
    }

    #[test]
    fn failures_back_off_without_tight_loops() {
        let mut auto = Autocompact::new(CompactionPolicy {
            min_turns_between: 1,
            ..CompactionPolicy::for_kind(crate::provider::Kind::Claude)
        });
        assert_eq!(
            auto.observe(usage(90_000, 100_000), true),
            CompactionDecision::Compact
        );
        auto.record_attempt(false);
        // primer fallo: gap = 1 + 2 = 3 turnos de espera.
        for _ in 0..2 {
            assert_eq!(
                auto.observe(usage(90_000, 100_000), true),
                CompactionDecision::Wait
            );
        }
        assert_eq!(
            auto.observe(usage(90_000, 100_000), true),
            CompactionDecision::Compact
        );
        auto.record_attempt(false);
        // segundo fallo: gap = 1 + 4 = 5.
        for _ in 0..4 {
            assert_eq!(
                auto.observe(usage(90_000, 100_000), true),
                CompactionDecision::Wait
            );
        }
        assert_eq!(
            auto.observe(usage(90_000, 100_000), true),
            CompactionDecision::Compact
        );
    }

    #[test]
    fn min_turns_between_is_respected() {
        let mut auto = Autocompact::new(CompactionPolicy {
            min_turns_between: 3,
            ..Default::default()
        });
        assert_eq!(
            auto.observe(usage(90_000, 100_000), true),
            CompactionDecision::Wait
        );
        assert_eq!(
            auto.observe(usage(90_000, 100_000), true),
            CompactionDecision::Wait
        );
        assert_eq!(
            auto.observe(usage(90_000, 100_000), true),
            CompactionDecision::Compact
        );
    }

    #[test]
    fn falls_back_to_default_window_and_waits_without_any_window() {
        let mut auto = Autocompact::new(CompactionPolicy {
            default_window: Some(1000),
            ..Default::default()
        });
        // Sin ventana reportada usa la de defecto: 850/1000 = 0.85 >= 0.8.
        assert_eq!(
            auto.observe(
                Usage {
                    used: 850,
                    window: None
                },
                true
            ),
            CompactionDecision::Wait // min_turns_between=2 por defecto: primer turno espera
        );
        assert_eq!(
            auto.observe(
                Usage {
                    used: 850,
                    window: None
                },
                true
            ),
            CompactionDecision::Compact
        );
        // Sin ventana reportada ni por defecto no se puede decidir.
        let mut auto = Autocompact::new(CompactionPolicy::default());
        assert_eq!(
            auto.observe(
                Usage {
                    used: 999_999,
                    window: None
                },
                true
            ),
            CompactionDecision::Wait
        );
        // Ventana cero tampoco cuenta como ventana.
        assert_eq!(
            auto.observe(
                Usage {
                    used: 10,
                    window: Some(0)
                },
                true
            ),
            CompactionDecision::Wait
        );
    }

    #[test]
    fn edge_cases_small_windows_giant_turns_and_clamping() {
        // Ventana diminuta con un turno gigante: used > window se satura a 1.0
        // y dispara en la primera observación con gap de 1 turno.
        let mut auto = Autocompact::new(CompactionPolicy {
            min_turns_between: 1,
            ..Default::default()
        });
        assert_eq!(
            auto.observe(usage(10_000, 100), true),
            CompactionDecision::Compact
        );
        // used = 0 nunca dispara.
        let mut auto = Autocompact::new(CompactionPolicy {
            min_turns_between: 1,
            ..Default::default()
        });
        assert_eq!(auto.observe(usage(0, 100), true), CompactionDecision::Wait);
        assert_eq!(auto.observe(usage(0, 100), true), CompactionDecision::Wait);
    }

    #[test]
    fn state_round_trips_through_json_for_persistence() {
        let mut auto = Autocompact::new(CompactionPolicy::for_kind(crate::provider::Kind::Codex));
        auto.observe(usage(90_000, 100_000), true);
        auto.record_attempt(false);
        let text = serde_json::to_string(&auto).unwrap();
        let restored: Autocompact = serde_json::from_str(&text).unwrap();
        assert_eq!(auto, restored);
        // Y sigue decidiendo igual tras restaurar.
        let mut restored = restored;
        assert_eq!(
            restored.observe(usage(90_000, 100_000), true),
            auto.observe(usage(90_000, 100_000), true)
        );
    }
}
