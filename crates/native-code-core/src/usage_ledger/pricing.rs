//! Model price table (USD per million tokens) and deterministic cost estimates.
//!
//! Built-in prices are list prices documented on 2026-12-20 from:
//! - Anthropic: <https://platform.claude.com/docs/en/about-claude/pricing>
//! - OpenAI: <https://developers.openai.com/api/docs/pricing.md>
//! - xAI: <https://docs.grok.com/developers/pricing>
//! - OpenCode Go: <https://opencode.ai/inference/go/v1/models>
//! - Google Gemini 4 Argon: <https://cloud.google.com/model-garden/pricing>
//!
//! Estimates use standard (non-batch, non-priority) short-context rates. A
//! model, or a token category for a model, without a documented price yields
//! `None`: the ledger never invents a zero cost for unknown pricing.

use serde::Deserialize;
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Tokens {
    pub input: u64,
    pub output: u64,
    pub cache_read: u64,
    pub cache_creation: u64,
}

impl Tokens {
    pub fn from_metrics(metrics: crate::agent::TurnMetrics) -> Self {
        Self {
            input: metrics.input_tokens,
            output: metrics.output_tokens,
            cache_read: metrics.cache_read_tokens,
            cache_creation: metrics.cache_write_tokens,
        }
    }

    pub fn total(self) -> u64 {
        self.input
            .saturating_add(self.output)
            .saturating_add(self.cache_read)
            .saturating_add(self.cache_creation)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ModelPrice {
    pub label: String,
    pub input: f64,
    pub output: f64,
    pub cache_read: Option<f64>,
    pub cache_write: Option<f64>,
}

impl ModelPrice {
    pub fn cost_usd(&self, tokens: &Tokens) -> Option<f64> {
        let mut cost = tokens.input as f64 / 1_000_000. * self.input
            + tokens.output as f64 / 1_000_000. * self.output;
        if tokens.cache_read > 0 {
            cost += tokens.cache_read as f64 / 1_000_000. * self.cache_read?;
        }
        if tokens.cache_creation > 0 {
            cost += tokens.cache_creation as f64 / 1_000_000. * self.cache_write?;
        }
        Some(cost)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct PricingTable {
    models: BTreeMap<String, ModelPrice>,
}

struct BuiltinPrice {
    id: &'static str,
    label: &'static str,
    input: f64,
    output: f64,
    cache_read: Option<f64>,
    cache_write: Option<f64>,
}

const fn price(
    id: &'static str,
    label: &'static str,
    input: f64,
    output: f64,
    cache_read: Option<f64>,
    cache_write: Option<f64>,
) -> BuiltinPrice {
    BuiltinPrice {
        id,
        label,
        input,
        output,
        cache_read,
        cache_write,
    }
}

const BUILTIN: &[BuiltinPrice] = &[
    // Anthropic (USD / MTok, 5-minute cache writes).
    price(
        "claude-fable-5-2",
        "Claude Fable 5.2",
        8.,
        40.,
        Some(0.20),
        Some(10.),
    ),
    price(
        "claude-fable-5-1",
        "Claude Fable 5.1",
        10.,
        50.,
        Some(0.25),
        Some(12.5),
    ),
    price(
        "claude-fable-5",
        "Claude Fable 5",
        10.,
        50.,
        Some(1.),
        Some(12.5),
    ),
    price(
        "claude-opus-5-5",
        "Claude Opus 5.5",
        4.,
        20.,
        Some(0.20),
        Some(5.),
    ),
    price(
        "claude-opus-5",
        "Claude Opus 5",
        5.,
        25.,
        Some(0.50),
        Some(6.25),
    ),
    price(
        "claude-opus-4-8",
        "Claude Opus 4.8",
        5.,
        25.,
        Some(0.50),
        Some(6.25),
    ),
    price(
        "claude-opus-4-7",
        "Claude Opus 4.7",
        5.,
        25.,
        Some(0.50),
        Some(6.25),
    ),
    price(
        "claude-opus-4-6",
        "Claude Opus 4.6",
        5.,
        25.,
        Some(0.50),
        Some(6.25),
    ),
    price(
        "claude-opus-4-5",
        "Claude Opus 4.5",
        5.,
        25.,
        Some(0.50),
        Some(6.25),
    ),
    price(
        "claude-sonnet-5-5",
        "Claude Sonnet 5.5",
        2.,
        10.,
        Some(0.10),
        Some(2.5),
    ),
    price(
        "claude-sonnet-5",
        "Claude Sonnet 5",
        2.,
        10.,
        Some(0.20),
        Some(2.5),
    ),
    price(
        "claude-sonnet-4-6",
        "Claude Sonnet 4.6",
        3.,
        15.,
        Some(0.30),
        Some(3.75),
    ),
    price(
        "claude-haiku-5-5",
        "Claude Haiku 5.5",
        0.10,
        0.50,
        Some(0.01),
        Some(0.125),
    ),
    price(
        "claude-haiku-4-5",
        "Claude Haiku 4.5",
        1.,
        5.,
        Some(0.10),
        Some(1.25),
    ),
    // OpenAI (Standard tier, short context, 30-minute cache writes when listed).
    price(
        "gpt-6.3-astra",
        "GPT-6.3 Astra",
        8.,
        40.,
        Some(0.40),
        Some(10.),
    ),
    price("gpt-6.2-sol", "GPT-6.2 Sol", 2., 10., Some(0.10), Some(2.5)),
    price(
        "gpt-6.1-terra",
        "GPT-6.1 Terra",
        1.,
        5.,
        Some(0.05),
        Some(1.25),
    ),
    price(
        "gpt-6-luna",
        "GPT-6 Luna",
        0.10,
        0.50,
        Some(0.01),
        Some(0.125),
    ),
    price(
        "gpt-6.2-astra",
        "GPT-6.2 Astra",
        8.,
        40.,
        Some(0.40),
        Some(10.),
    ),
    price("gpt-6-astra", "GPT-6 Astra", 10., 50., Some(1.), Some(12.5)),
    price("gpt-6.1-sol", "GPT-6.1 Sol", 2., 10., Some(0.10), Some(2.5)),
    price("gpt-6-sol", "GPT-6 Sol", 2., 10., Some(0.20), Some(2.5)),
    price(
        "gpt-5.6-sol",
        "GPT-5.6 Sol",
        5.,
        30.,
        Some(0.50),
        Some(6.25),
    ),
    price(
        "gpt-5.6-terra",
        "GPT-5.6 Terra",
        2.,
        12.,
        Some(0.20),
        Some(2.5),
    ),
    price(
        "gpt-5.6-luna",
        "GPT-5.6 Luna",
        0.20,
        1.20,
        Some(0.02),
        Some(0.25),
    ),
    price("gpt-5.5", "GPT-5.5", 5., 30., Some(0.50), None),
    price("gpt-5.5-pro", "GPT-5.5 Pro", 30., 180., None, None),
    price("gpt-5.4", "GPT-5.4", 2.50, 15., Some(0.25), None),
    price("gpt-5.4-pro", "GPT-5.4 Pro", 30., 180., None, None),
    price(
        "gpt-5.4-mini",
        "GPT-5.4 mini",
        0.75,
        4.50,
        Some(0.075),
        None,
    ),
    price("gpt-5.4-nano", "GPT-5.4 nano", 0.20, 1.25, Some(0.02), None),
    price("gpt-5.2", "GPT-5.2", 1.75, 14., Some(0.175), None),
    price("gpt-5.2-pro", "GPT-5.2 Pro", 21., 168., None, None),
    price("gpt-5.1", "GPT-5.1", 1.25, 10., Some(0.125), None),
    price("gpt-4.1", "GPT-4.1", 2., 8., Some(0.50), None),
    price("gpt-4.1-mini", "GPT-4.1 mini", 0.40, 1.60, Some(0.10), None),
    price("gpt-4o", "GPT-4o", 2.50, 10., Some(1.25), None),
    price("gpt-4o-mini", "GPT-4o mini", 0.15, 0.60, Some(0.075), None),
    // xAI (short context, <200k prompt tokens).
    price("grok-4.7", "Grok 4.7", 2., 6., Some(0.50), None),
    price("grok-4.6", "Grok 4.6", 2., 6., Some(0.50), None),
    price("grok-4.5", "Grok 4.5", 2., 6., Some(0.30), None),
    price("grok-4.3", "Grok 4.3", 1.25, 2.50, Some(0.20), None),
    price(
        "grok-4.20-0309-reasoning",
        "Grok 4.20 (reasoning)",
        1.25,
        2.50,
        Some(0.20),
        None,
    ),
    price(
        "grok-4.20-0309-non-reasoning",
        "Grok 4.20",
        1.25,
        2.50,
        Some(0.20),
        None,
    ),
    price(
        "grok-4.20-multi-agent-0309",
        "Grok 4.20 Multi-Agent",
        1.25,
        2.50,
        Some(0.20),
        None,
    ),
    // OpenCode Go plan list prices (USD / MTok) from its public models catalog.
    price(
        "deepseek-v4.1-flash",
        "DeepSeek V4.1 Flash",
        0.15,
        0.60,
        Some(0.003),
        None,
    ),
    price(
        "deepseek-v4-pro",
        "DeepSeek V4 Pro",
        0.66,
        1.98,
        Some(0.022),
        None,
    ),
    price("glm-5.3", "GLM-5.3", 1.40, 4.40, Some(0.26), None),
    price(
        "glm-5.3-flash",
        "GLM-5.3 Flash",
        0.15,
        0.50,
        Some(0.03),
        None,
    ),
    price("glm-5.4", "GLM-5.4", 1.40, 4.40, Some(0.26), None),
    price("kimi-k3", "Kimi K3", 3., 15., Some(0.30), Some(3.)),
    price(
        "kimi-k3.1-pro",
        "Kimi K3.1 Pro",
        2.,
        10.,
        Some(0.20),
        Some(2.),
    ),
    price("qwen3.8-max", "Qwen3.8 Max", 2., 6., Some(0.25), Some(2.5)),
    price(
        "qwen3.8-flash",
        "Qwen3.8 Flash",
        0.15,
        0.47,
        Some(0.016),
        Some(0.20),
    ),
    price(
        "qwen3.7-plus",
        "Qwen3.7 Plus",
        0.40,
        1.60,
        Some(0.04),
        Some(0.50),
    ),
    price("minimax-m3", "MiniMax M3", 0.30, 1.20, Some(0.06), None),
    price(
        "minimax-m3.1-flash",
        "MiniMax M3.1 Flash",
        0.15,
        0.60,
        Some(0.015),
        None,
    ),
    price("minimax-m4", "MiniMax M4", 0.80, 3.10, Some(0.05), None),
    price("hy4", "Hy4", 0.834, 2.501, Some(0.042), None),
    price("step-5", "Step 5", 1., 2.70, Some(0.10), None),
    price(
        "mimo-v2.6-pro",
        "MiMo-V2.6-Pro",
        0.435,
        0.87,
        Some(0.003625),
        None,
    ),
    price(
        "mimo-v2.6-flash",
        "MiMo-V2.6-Flash",
        0.14,
        0.28,
        Some(0.0028),
        None,
    ),
    price(
        "deepseek-v4.1-flash-fast",
        "DeepSeek V4.1 Flash Fast",
        0.30,
        1.20,
        Some(0.006),
        None,
    ),
    price("glm-5.3-fast", "GLM-5.3 Fast", 2.80, 8.80, Some(0.52), None),
    price(
        "kimi-k3.1-pro-fast",
        "Kimi K3.1 Pro Fast",
        4.,
        20.,
        Some(0.40),
        Some(4.),
    ),
    // Google Gemini 4 Argon (global endpoint, standard tier).
    price(
        "gemini-4-argon",
        "Gemini 4 Argon",
        4.,
        20.,
        Some(0.20),
        None,
    ),
];

/// Stable display label for a built-in model; unknown ids keep their raw name.
pub fn model_display_name(model: &str) -> String {
    let key = PricingTable::normalize_model(model);
    BUILTIN
        .iter()
        .find(|entry| entry.id == key)
        .map(|entry| entry.label.to_owned())
        .unwrap_or_else(|| model.trim().to_owned())
}

#[derive(Deserialize)]
struct PricingOverride {
    #[serde(default)]
    models: BTreeMap<String, PriceOverride>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PriceOverride {
    label: Option<String>,
    input: Option<f64>,
    output: Option<f64>,
    #[serde(alias = "cache_read", alias = "cacheReadPerMillion")]
    cache_read: Option<f64>,
    #[serde(
        alias = "cache_write",
        alias = "cacheCreation",
        alias = "cache_creation",
        alias = "cacheWritePerMillion"
    )]
    cache_write: Option<f64>,
}

fn checked_rate(value: f64, field: &str, model: &str) -> Result<f64, String> {
    if value.is_finite() && value >= 0. {
        Ok(value)
    } else {
        Err(format!(
            "Usage pricing for {model} has an invalid {field}: expected a non-negative USD/MTok rate"
        ))
    }
}

impl PricingTable {
    pub fn builtin() -> Self {
        let models = BUILTIN
            .iter()
            .map(|entry| {
                (
                    entry.id.to_owned(),
                    ModelPrice {
                        label: entry.label.to_owned(),
                        input: entry.input,
                        output: entry.output,
                        cache_read: entry.cache_read,
                        cache_write: entry.cache_write,
                    },
                )
            })
            .collect();
        Self { models }
    }

    /// Model ids arrive as catalog handles (`claude:claude-opus-5-5`), provider
    /// routes (`anthropic/claude-sonnet-5`), or plain ids. Pricing keys are the
    /// lowercase model leaf.
    pub fn normalize_model(model: &str) -> String {
        let model = model.trim().to_ascii_lowercase();
        let model = model
            .rsplit_once(':')
            .map_or(model.as_str(), |(_, leaf)| leaf);
        model
            .rsplit_once('/')
            .map_or(model, |(_, leaf)| leaf)
            .to_owned()
    }

    pub fn price_for(&self, model: &str) -> Option<&ModelPrice> {
        let key = Self::normalize_model(model);
        if let Some(price) = self.models.get(&key) {
            return Some(price);
        }
        // Dated snapshots (for example claude-haiku-4-5-20251001) inherit the
        // documented alias price when its base id is in the table.
        let snapshot = key
            .strip_suffix("-latest")
            .or_else(|| {
                let (base, date) = key.rsplit_once('-')?;
                (date.len() == 8 && date.bytes().all(|b| b.is_ascii_digit())).then_some(base)
            })
            .unwrap_or(&key);
        self.models.get(snapshot)
    }

    pub fn label(&self, model: &str) -> String {
        self.price_for(model)
            .map(|price| price.label.clone())
            .unwrap_or_else(|| model.to_owned())
    }

    /// Known models only. Missing cache-read/cache-write rates make a turn
    /// whose tokens include that category unpriceable instead of free.
    pub fn estimate_usd(&self, model: &str, tokens: &Tokens) -> Option<f64> {
        self.price_for(model)?.cost_usd(tokens)
    }

    /// Merges a JSON override (`{"models": {"my-model": {...}}}`) over the
    /// built-in table. Overrides with only some fields patch the existing model.
    pub fn with_overrides_json(mut self, raw: &str) -> Result<Self, String> {
        if raw.trim().is_empty() {
            return Ok(self);
        }
        let overrides: PricingOverride = serde_json::from_str(raw)
            .map_err(|error| format!("Invalid usage pricing JSON: {error}"))?;
        for (model, patch) in overrides.models {
            let key = Self::normalize_model(&model);
            if key.is_empty() {
                return Err("Usage pricing contains an empty model id".into());
            }
            let existing = self.models.get(&key).cloned();
            let label = patch
                .label
                .filter(|label| !label.trim().is_empty())
                .or_else(|| existing.as_ref().map(|price| price.label.clone()))
                .unwrap_or_else(|| model.trim().to_owned());
            let input = match (patch.input, existing.as_ref().map(|price| price.input)) {
                (Some(value), _) => checked_rate(value, "input", &key)?,
                (None, Some(value)) => value,
                (None, None) => {
                    return Err(format!(
                        "Usage pricing for {key} needs an input rate (USD per 1M tokens)"
                    ));
                }
            };
            let output = match (patch.output, existing.as_ref().map(|price| price.output)) {
                (Some(value), _) => checked_rate(value, "output", &key)?,
                (None, Some(value)) => value,
                (None, None) => {
                    return Err(format!(
                        "Usage pricing for {key} needs an output rate (USD per 1M tokens)"
                    ));
                }
            };
            let cache_read = match (
                patch.cache_read,
                existing.as_ref().and_then(|price| price.cache_read),
            ) {
                (Some(value), _) => Some(checked_rate(value, "cacheRead", &key)?),
                (None, Some(value)) => Some(value),
                (None, None) => None,
            };
            let cache_write = match (
                patch.cache_write,
                existing.as_ref().and_then(|price| price.cache_write),
            ) {
                (Some(value), _) => Some(checked_rate(value, "cacheWrite", &key)?),
                (None, Some(value)) => Some(value),
                (None, None) => None,
            };
            self.models.insert(
                key,
                ModelPrice {
                    label,
                    input,
                    output,
                    cache_read,
                    cache_write,
                },
            );
        }
        Ok(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tokens(input: u64, output: u64, read: u64, write: u64) -> Tokens {
        Tokens {
            input,
            output,
            cache_read: read,
            cache_creation: write,
        }
    }

    #[test]
    fn documented_prices_estimate_each_token_category() {
        let table = PricingTable::builtin();
        // Claude Opus 5.5: $4 input, $20 output, $0.20 cache read, $5 cache write.
        let cost = table
            .estimate_usd(
                "claude:claude-opus-5-5",
                &tokens(1_000_000, 500_000, 2_000_000, 100_000),
            )
            .unwrap();
        let expected = 4.0 + 10.0 + 0.40 + 0.50;
        assert!((cost - expected).abs() < 1e-9, "{cost} != {expected}");
        assert_eq!(
            PricingTable::normalize_model("anthropic/claude-sonnet-5"),
            "claude-sonnet-5"
        );
        assert_eq!(table.label("openai/gpt-6.1-sol"), "GPT-6.1 Sol");
        assert_eq!(
            table.estimate_usd("gpt-6.1-sol", &tokens(1_000_000, 1_000_000, 0, 0)),
            Some(12.0)
        );
    }

    #[test]
    fn unknown_models_and_unlisted_token_categories_have_no_estimate() {
        let table = PricingTable::builtin();
        assert_eq!(
            table.estimate_usd("mystery-model", &tokens(10, 10, 0, 0)),
            None
        );
        // GPT-5.4 lists no cache-write rate: writing tokens cannot be priced.
        assert_eq!(
            table.estimate_usd("gpt-5.4", &tokens(1_000, 1_000, 0, 1)),
            None
        );
        assert_eq!(
            table.estimate_usd("gpt-5.4", &tokens(1_000, 1_000, 1_000, 0)),
            Some(0.0025 + 0.015 + 0.00025)
        );
        // Dated Claude snapshots inherit the base model row.
        assert!(table
            .estimate_usd("claude-haiku-4-4-20251001", &tokens(1, 1, 0, 0))
            .is_none());
        assert!(table
            .estimate_usd("claude-haiku-4-5-20251001", &tokens(1_000_000, 0, 0, 401))
            .is_some());
        assert_eq!(model_display_name("claude-opus-5-5"), "Claude Opus 5.5");
        assert_eq!(model_display_name("custom-model"), "custom-model");
    }

    #[test]
    fn json_overrides_add_patch_and_reject_invalid_rates() {
        let raw = r#"{
            "models": {
                "my-custom-model": {"label": "My Model", "input": 1.5, "output": 4.0, "cacheRead": 0.2, "cacheWrite": 1.5},
                "claude-opus-5-5": {"output": 24.0}
            }
        }"#;
        let table = PricingTable::builtin().with_overrides_json(raw).unwrap();
        assert_eq!(
            table.estimate_usd(
                "my-custom-model",
                &tokens(1_000_000, 1_000_000, 1_000_000, 1_000_000)
            ),
            Some(1.5 + 4.0 + 0.2 + 1.5)
        );
        assert_eq!(
            table.estimate_usd("claude-opus-5-5", &tokens(1_000_000, 1_000_000, 0, 0)),
            Some(4.0 + 24.0)
        );
        assert_eq!(table.label("my-custom-model"), "My Model");
        assert!(PricingTable::builtin()
            .with_overrides_json(r#"{"models":{"missing-rates":{"input":1}}}"#)
            .is_err());
        assert!(PricingTable::builtin()
            .with_overrides_json(r#"{"models":{"bad":{"input":-1,"output":2}}}"#)
            .is_err());
        assert!(PricingTable::builtin()
            .with_overrides_json(r#"{"models":{"bad":{"input":1,"output":2,"cacheRead":-3}}}"#)
            .is_err());
    }
}
