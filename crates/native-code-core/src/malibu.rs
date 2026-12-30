//! Malibu free preset: RFC 8628 device sign-in, the live `/v1/models`
//! catalog with `free_access` metadata, Vault-backed API keys and the managed
//! Pi harness configuration.
//!
//! The API key returned by Malibu's device sign-in is stored only in the
//! encrypted Vault. Harness configuration files reference the environment
//! variable `MALIBU_API_KEY`, which Native Code injects from the Vault when it
//! spawns Pi/omp processes; no secret is written to plaintext files.
use crate::vault::{EntryInput, EntryKind, EntryView, Scope, VaultService};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::{
    collections::HashSet,
    io::Read,
    path::{Path, PathBuf},
    process::Command,
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};
use zeroize::Zeroizing;

pub const ID: &str = "malibu";
pub const BASE_URL: &str = "https://api.malibu.tech/v1";
pub const CONNECT_URL: &str = "https://malibu.tech/console/connect";
pub const CONSOLE_URL: &str = "https://malibu.tech/console/keys/";
pub const REFERRAL_REF: &str = "nativecode";
pub const PI_DOCS_URL: &str = "https://pi.dev/";
pub const CLIENT_NAME: &str = "native-code";
pub const ENV_VAR: &str = "MALIBU_API_KEY";
pub const VAULT_ENTRY_NAME: &str = "Malibu API key";
pub const VAULT_TAG: &str = "malibu";
pub const STATE_FILE: &str = "malibu.json";
pub const STATE_VERSION: u32 = 1;
pub const HARNESS_PROVIDER: &str = "malibu";
pub const PREFERRED_FREE_MODEL: &str = "gpt-6-luna-free";
pub const PAID_FREE_MODEL: &str = "deepseek-v4.1-flash-1214-free";
pub const CATALOG_TIMEOUT: Duration = Duration::from_secs(15);
pub const PI_PACKAGE: &str = "@earendil-works/pi-coding-agent";
pub const PI_INSTALL_COMMAND: &str = "npm install -g @earendil-works/pi-coding-agent";

/// Paid models written to the Pi config next to the live free routes so the
/// model picker has useful paid choices once the user tops up or subscribes.
const CURATED_PAID_MODELS: [&str; 4] = [
    "deepseek-v4.1-flash-1214",
    "deepseek-v4.1-flash",
    "glm-5.3-flash-uncensored",
    "deepseek-v4.1-flash-1214-uncensored-tee",
];

const MAX_HTTP_BYTES: u64 = 2 * 1024 * 1024;
const MAX_ERROR_BODY: u64 = 8 * 1024;
const MAX_STATE_BYTES: u64 = 512 * 1024;
const MAX_CONFIG_BYTES: u64 = 1024 * 1024;

#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum Tier {
    #[default]
    TestDrive,
    EntryPaid,
    ProPlus,
}

impl Tier {
    pub fn from_id(id: &str) -> Option<Self> {
        match id.trim().to_ascii_lowercase().as_str() {
            "test_drive" => Some(Self::TestDrive),
            "entry_paid" => Some(Self::EntryPaid),
            "pro_plus" => Some(Self::ProPlus),
            _ => None,
        }
    }
    pub fn id(self) -> &'static str {
        match self {
            Self::TestDrive => "test_drive",
            Self::EntryPaid => "entry_paid",
            Self::ProPlus => "pro_plus",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::TestDrive => "Test Drive",
            Self::EntryPaid => "Entry Paid",
            Self::ProPlus => "Pro & Up",
        }
    }
    /// Daily free request allowance documented by Malibu for each tier.
    pub fn allowance(self) -> u32 {
        match self {
            Self::TestDrive => 25,
            Self::EntryPaid => 100,
            Self::ProPlus => 250,
        }
    }
    pub fn rank(self) -> u8 {
        self as u8
    }
}

/// Best-effort account readiness returned once by the winning device poll.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AccountStatus {
    pub funded: bool,
    pub plan_tier: String,
    pub unlimited_active: bool,
}

impl AccountStatus {
    /// Map Malibu's coarse account flags to the free catalog's minimum tier.
    pub fn tier(&self) -> Tier {
        let plan = self.plan_tier.trim().to_ascii_lowercase();
        if self.unlimited_active
            || plan.contains("pro")
            || plan.contains("max")
            || plan.contains("unlimited")
        {
            Tier::ProPlus
        } else if self.funded
            || plan.contains("starter")
            || plan.contains("builder")
            || plan.contains("entry")
        {
            Tier::EntryPaid
        } else {
            Tier::TestDrive
        }
    }
}

/// Structured `free_access` metadata of a `-free` route.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct FreeAccess {
    pub min_tier: String,
    pub requires: String,
    pub paid_alternative: Option<String>,
    pub expires_at: Option<String>,
}

impl FreeAccess {
    pub fn tier(&self) -> Option<Tier> {
        Tier::from_id(&self.min_tier)
    }
    pub fn is_available(&self, account_tier: Tier) -> bool {
        self.tier().is_some_and(|min| min <= account_tier)
    }
    /// Human explanation of what unlocks this free route.
    pub fn unlock_hint(&self) -> String {
        match self.requires.trim() {
            "verified_account" => "Verified GitHub or Google signup".into(),
            "active_paid_subscription_or_deposit" => "$5+ deposit, Starter or Builder plan".into(),
            "pro_max_or_unlimited_subscription" => "Pro, Max or Unlimited plan".into(),
            other if !other.is_empty() => other.replace('_', " "),
            _ => match self.tier() {
                Some(tier) => format!("{} tier", tier.label()),
                None if !self.min_tier.is_empty() => self.min_tier.clone(),
                None => "Higher Malibu tier".into(),
            },
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Model {
    pub id: String,
    pub name: String,
    pub context_window: Option<u64>,
    pub max_output_tokens: Option<u64>,
    pub tools: bool,
    pub reasoning: bool,
    pub vision: bool,
    pub free: Option<FreeAccess>,
}

pub fn display_name(id: &str) -> String {
    match id {
        "glm-5.3-flash-free" => "GLM 5.3 Flash Free".into(),
        "deepseek-v4.1-flash-1214-free" => "DeepSeek V4.1 Flash 1214 Free".into(),
        "deepseek-v4.1-flash-1214-uncensored-free" => {
            "DeepSeek V4.1 Flash 1214 Uncensored Free".into()
        }
        "gpt-6-luna-free" => "GPT-6 Luna Free".into(),
        "glm-5.3-flash-uncensored" => "GLM 5.3 Flash Uncensored".into(),
        "deepseek-v4.1-flash-1214" => "DeepSeek V4.1 Flash 1214".into(),
        "deepseek-v4.1-flash-1214-uncensored-tee" => {
            "DeepSeek V4.1 Flash 1214 Uncensored TEE".into()
        }
        "deepseek-v4.1-flash" => "DeepSeek V4.1 Flash".into(),
        other => other.to_owned(),
    }
}

fn preferred_free_rank(id: &str) -> u8 {
    match id {
        PREFERRED_FREE_MODEL => 0,
        PAID_FREE_MODEL => 1,
        "deepseek-v4.1-flash-1214-uncensored-free" => 2,
        _ => 4,
    }
}

/// Live model catalog parsed from `GET /v1/models`, including `free_access`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Catalog {
    pub models: Vec<Model>,
    pub fetched_ms: i64,
}

impl Catalog {
    pub fn find(&self, id: &str) -> Option<&Model> {
        self.models.iter().find(|model| model.id == id)
    }
    /// Free routes ordered by the minimum tier required, then by preference.
    pub fn free_models(&self) -> Vec<&Model> {
        let mut free: Vec<&Model> = self
            .models
            .iter()
            .filter(|model| model.free.is_some())
            .collect();
        free.sort_by_key(|model| {
            (
                model
                    .free
                    .as_ref()
                    .and_then(FreeAccess::tier)
                    .map(Tier::rank)
                    .unwrap_or(99),
                preferred_free_rank(&model.id),
            )
        });
        free
    }
    fn is_free_usable(model: &Model, account: Option<&AccountStatus>) -> bool {
        match &model.free {
            None => true,
            Some(free) => match account.map(AccountStatus::tier) {
                Some(tier) => free.is_available(tier),
                None => true,
            },
        }
    }
    /// Whether a previously selected model is still present and usable.
    pub fn is_usable(&self, id: &str, account: Option<&AccountStatus>) -> bool {
        self.find(id)
            .is_some_and(|model| Self::is_free_usable(model, account))
    }
    /// Tier-aware free default: new signups get `gpt-6-luna-free`; paid
    /// tiers get `deepseek-v4.1-flash-1214-free` when it is available.
    pub fn default_free(&self, account: Option<&AccountStatus>) -> Option<String> {
        let tier = account.map(AccountStatus::tier).unwrap_or(Tier::TestDrive);
        let free = self.free_models();
        if free.is_empty() {
            return None;
        }
        let usable = |model: &Model| model.free.as_ref().is_some_and(|f| f.is_available(tier));
        if tier >= Tier::EntryPaid {
            if let Some(model) = free
                .iter()
                .find(|model| model.id == PAID_FREE_MODEL && usable(model))
            {
                return Some(model.id.clone());
            }
        }
        if let Some(model) = free
            .iter()
            .find(|model| model.id == PREFERRED_FREE_MODEL && usable(model))
        {
            return Some(model.id.clone());
        }
        let mut unlocked: Vec<&Model> = free.iter().copied().filter(|m| usable(m)).collect();
        unlocked.sort_by_key(|model| {
            (
                std::cmp::Reverse(model.context_window.unwrap_or(0)),
                preferred_free_rank(&model.id),
            )
        });
        if let Some(model) = unlocked.first() {
            return Some(model.id.clone());
        }
        // The account tier may be lower than every advertised route (or the
        // gateway added a tier this build does not know yet). Keep a visible
        // default; the card marks it locked with the reason.
        free.first().map(|model| model.id.clone())
    }
    /// Sensible default model: the tier-aware free route when one exists, or
    /// a paid coding model when the gateway advertises no free routes.
    pub fn default_model(&self, account: Option<&AccountStatus>) -> Option<String> {
        if let Some(id) = self.default_free(account) {
            return Some(id);
        }
        for id in [
            "deepseek-v4.1-flash-1214",
            "deepseek-v4.1-flash",
            "glm-5.3-flash-uncensored",
        ] {
            if self.models.iter().any(|model| model.id == id) {
                return Some(id.to_owned());
            }
        }
        self.models
            .iter()
            .find(|model| model.tools)
            .map(|model| model.id.clone())
    }
    /// Models written to the Pi provider: every live free route plus a small
    /// curated set of paid coding models that work on the same key.
    pub fn harness_models(&self) -> Vec<&Model> {
        let mut picked: Vec<&Model> = Vec::new();
        let mut seen: HashSet<&str> = HashSet::new();
        for model in self.free_models() {
            if seen.insert(model.id.as_str()) {
                picked.push(model);
            }
        }
        for id in CURATED_PAID_MODELS {
            if let Some(model) = self
                .models
                .iter()
                .find(|model| model.id == id && model.tools)
            {
                if seen.insert(model.id.as_str()) {
                    picked.push(model);
                }
            }
        }
        if picked.is_empty() {
            for model in self.models.iter().filter(|model| model.tools).take(8) {
                if seen.insert(model.id.as_str()) {
                    picked.push(model);
                }
            }
        }
        picked
    }
}

fn http_agent(timeout: Duration) -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout_connect(timeout)
        .timeout_read(timeout)
        .timeout_write(timeout)
        .timeout(timeout)
        .redirects(0)
        .build()
}

fn read_bounded(response: ureq::Response, limit: u64) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    response
        .into_reader()
        .take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| format!("Cannot read HTTP response: {error}"))?;
    if bytes.len() as u64 > limit {
        return Err("HTTP response exceeded its limit.".into());
    }
    Ok(bytes)
}

fn http_error(context: &str, status: u16, body: &[u8]) -> String {
    let text = String::from_utf8_lossy(body);
    let value = serde_json::from_str::<Value>(&text).ok();
    let detail = value
        .as_ref()
        .and_then(|value| {
            value
                .pointer("/error/message")
                .and_then(Value::as_str)
                .or_else(|| {
                    value
                        .pointer("/error/error_description")
                        .and_then(Value::as_str)
                })
                .or_else(|| value.get("error_description").and_then(Value::as_str))
                .or_else(|| value.get("message").and_then(Value::as_str))
                .or_else(|| value.get("error").and_then(Value::as_str))
                .map(str::trim)
                .filter(|detail| !detail.is_empty())
                .map(str::to_owned)
        })
        .or_else(|| {
            text.lines()
                .next()
                .map(str::trim)
                .filter(|line| !line.is_empty())
                .map(str::to_owned)
        });
    match detail {
        Some(detail) => format!(
            "{context} (HTTP {status}): {}",
            detail.chars().take(200).collect::<String>()
        ),
        None => format!("{context} (HTTP {status})."),
    }
}

fn offline_error(error: &ureq::Transport) -> String {
    format!(
        "Offline: cannot reach Malibu ({}). Check your connection and try again.",
        error.message().unwrap_or("connection failed")
    )
}

fn error_code<'a>(value: &'a Value) -> Option<&'a str> {
    value
        .get("error")
        .and_then(|error| {
            error
                .as_str()
                .or_else(|| error.get("code").and_then(Value::as_str))
        })
        .or_else(|| value.get("code").and_then(Value::as_str))
}

/// Adds the Native Code referral parameter (`ref=nativecode`) to `url` without
/// dropping existing query parameters or any fragment. An existing `ref`
/// parameter is replaced so the result is idempotent.
pub fn referral_url(url: &str) -> String {
    let trimmed = url.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let (head, fragment) = match trimmed.split_once('#') {
        Some((head, fragment)) => (head, Some(fragment)),
        None => (trimmed, None),
    };
    let (base, query) = match head.split_once('?') {
        Some((base, query)) => (base, query),
        None => (head, ""),
    };
    let mut params: Vec<&str> = Vec::new();
    for pair in query.split('&').filter(|pair| !pair.is_empty()) {
        let key = pair.split_once('=').map_or(pair, |(key, _)| key);
        if key != "ref" {
            params.push(pair);
        }
    }
    let referral = format!("ref={REFERRAL_REF}");
    params.push(referral.as_str());
    let mut out = String::with_capacity(trimmed.len() + 20);
    out.push_str(base);
    out.push('?');
    out.push_str(&params.join("&"));
    if let Some(fragment) = fragment {
        out.push('#');
        out.push_str(fragment);
    }
    out
}

/// Malibu Console URL for upgrade and billing CTAs, attributed to Native Code.
pub fn console_url() -> String {
    referral_url(CONSOLE_URL)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeviceAuth {
    pub user_code: String,
    pub verification_uri: String,
    pub verification_uri_complete: String,
    pub expires_in: u64,
    pub interval: u64,
}

impl DeviceAuth {
    /// Browser URL opened after starting sign-in; keeps the server's code and
    /// query parameters and adds the Native Code referral parameter.
    pub fn open_url(&self) -> String {
        let base = if self.verification_uri_complete.trim().is_empty() {
            &self.verification_uri
        } else {
            &self.verification_uri_complete
        };
        referral_url(base)
    }
}

pub struct DeviceStart {
    pub auth: DeviceAuth,
    device_code: Zeroizing<String>,
}

impl std::fmt::Debug for DeviceStart {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DeviceStart")
            .field("auth", &self.auth)
            .field("device_code", &"••••")
            .finish()
    }
}

pub struct DeviceApproval {
    pub api_key: Zeroizing<String>,
    pub key_prefix: Option<String>,
    pub account_status: Option<AccountStatus>,
}

impl DeviceApproval {
    fn new(
        api_key: Zeroizing<String>,
        key_prefix: Option<String>,
        account_status: Option<AccountStatus>,
    ) -> Self {
        Self {
            api_key,
            key_prefix,
            account_status,
        }
    }
}

impl std::fmt::Debug for DeviceApproval {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DeviceApproval")
            .field("api_key", &"••••")
            .field("key_prefix", &self.key_prefix)
            .field("account_status", &self.account_status)
            .finish()
    }
}

#[derive(Debug)]
pub enum PollStatus {
    Pending,
    SlowDown {
        interval: Option<u64>,
    },
    Approved(DeviceApproval),
    Denied,
    Expired,
    InvalidGrant,
    /// Non-retryable server rejection with a human-readable reason.
    Failed(String),
}

/// The device code stays in memory; the caller displays `auth` and polls.
pub fn device_start_at(base_url: &str, client_name: &str) -> Result<DeviceStart, String> {
    let base = base_url.trim_end_matches('/');
    let url = format!("{base}/auth/device/start");
    let body = json!({ "client_name": client_name, "ref": REFERRAL_REF }).to_string();
    let agent = http_agent(Duration::from_secs(20));
    let response = match agent
        .post(&url)
        .set("Accept", "application/json")
        .set("Content-Type", "application/json")
        .send_string(&body)
    {
        Ok(response) => response,
        Err(ureq::Error::Status(status, response)) => {
            let body = read_bounded(response, MAX_ERROR_BODY).unwrap_or_default();
            return Err(match status {
                429 => {
                    "Malibu sign-in is rate limiting requests (HTTP 429). Try again shortly.".into()
                }
                500..=599 => format!(
                    "Malibu sign-in is temporarily unavailable (HTTP {status}). Try again shortly."
                ),
                _ => http_error("Malibu could not start sign-in", status, &body),
            });
        }
        Err(ureq::Error::Transport(error)) => return Err(offline_error(&error)),
    };
    let bytes = read_bounded(response, MAX_HTTP_BYTES)?;
    let value: Value = serde_json::from_slice(&bytes)
        .map_err(|_| "Malibu returned an unreadable sign-in reply.".to_string())?;
    let device_code = value["device_code"]
        .as_str()
        .map(str::trim)
        .filter(|code| !code.is_empty())
        .ok_or("Malibu sign-in did not return a device code.")?;
    let user_code = value["user_code"]
        .as_str()
        .map(str::trim)
        .filter(|code| !code.is_empty())
        .ok_or("Malibu sign-in did not return a user code.")?
        .to_owned();
    let verification_uri = value["verification_uri"]
        .as_str()
        .map(str::trim)
        .filter(|uri| !uri.is_empty())
        .unwrap_or(CONNECT_URL)
        .to_owned();
    let verification_uri_complete = value["verification_uri_complete"]
        .as_str()
        .map(str::trim)
        .filter(|uri| !uri.is_empty())
        .map(str::to_owned)
        .unwrap_or_default();
    let expires_in = value["expires_in"]
        .as_u64()
        .filter(|seconds| *seconds > 0)
        .unwrap_or(600);
    let interval = value["interval"]
        .as_u64()
        .filter(|seconds| *seconds > 0)
        .unwrap_or(5);
    Ok(DeviceStart {
        auth: DeviceAuth {
            user_code,
            verification_uri,
            verification_uri_complete,
            expires_in,
            interval,
        },
        device_code: Zeroizing::new(device_code.to_owned()),
    })
}

fn parse_poll_status(status: u16, body: &[u8]) -> Result<PollStatus, String> {
    let value = serde_json::from_slice::<Value>(body).ok();
    if status == 200 {
        let Some(value) = value.as_ref() else {
            return Ok(PollStatus::Failed(
                "Malibu returned an unreadable sign-in reply.".into(),
            ));
        };
        let api_key = value["api_key"]
            .as_str()
            .or_else(|| value["access_token"].as_str())
            .map(str::trim)
            .filter(|key| !key.is_empty());
        let Some(api_key) = api_key else {
            return Ok(PollStatus::Failed(
                "Malibu approved the sign-in but returned no API key.".into(),
            ));
        };
        let key_prefix = value["key_prefix"]
            .as_str()
            .map(str::trim)
            .filter(|prefix| !prefix.is_empty())
            .map(str::to_owned);
        let account_status = value
            .get("account_status")
            .filter(|status| status.is_object())
            .and_then(|status| serde_json::from_value::<AccountStatus>(status.clone()).ok());
        return Ok(PollStatus::Approved(DeviceApproval::new(
            Zeroizing::new(api_key.to_owned()),
            key_prefix,
            account_status,
        )));
    }
    if let Some(code) = value.as_ref().and_then(error_code) {
        match code {
            "authorization_pending" => return Ok(PollStatus::Pending),
            "slow_down" => {
                let interval = value.as_ref().and_then(|value| {
                    value
                        .get("interval")
                        .and_then(Value::as_u64)
                        .or_else(|| value.pointer("/error/interval").and_then(Value::as_u64))
                });
                return Ok(PollStatus::SlowDown { interval });
            }
            "access_denied" => return Ok(PollStatus::Denied),
            "expired_token" => return Ok(PollStatus::Expired),
            "invalid_grant" => return Ok(PollStatus::InvalidGrant),
            _ => {}
        }
    }
    if status == 429 || status >= 500 {
        return Err(format!(
            "Malibu sign-in is temporarily unavailable (HTTP {status}). Retrying."
        ));
    }
    if (400..500).contains(&status) {
        return Ok(PollStatus::Failed(http_error(
            "Malibu sign-in was rejected",
            status,
            body,
        )));
    }
    Err(format!("Malibu sign-in failed (HTTP {status})."))
}

/// One poll against `/auth/device/poll`. Transport and 429/5xx errors return
/// `Err` so the worker retries with backoff; RFC 8628 states map to
/// [`PollStatus`]; non-retryable rejections return [`PollStatus::Failed`].
pub fn device_poll_at(
    base_url: &str,
    device_code: &str,
    timeout: Duration,
) -> Result<PollStatus, String> {
    let base = base_url.trim_end_matches('/');
    let url = format!("{base}/auth/device/poll");
    let body = json!({ "device_code": device_code }).to_string();
    let agent = http_agent(timeout);
    let response = match agent
        .post(&url)
        .set("Accept", "application/json")
        .set("Content-Type", "application/json")
        .send_string(&body)
    {
        Ok(response) => response,
        Err(ureq::Error::Status(status, response)) => {
            let bytes = read_bounded(response, MAX_ERROR_BODY).unwrap_or_default();
            return parse_poll_status(status, &bytes);
        }
        Err(ureq::Error::Transport(error)) => return Err(offline_error(&error)),
    };
    let bytes = read_bounded(response, MAX_HTTP_BYTES)?;
    parse_poll_status(200, &bytes)
}

#[derive(Clone, Debug)]
pub struct DeviceFlowOptions {
    pub client_name: String,
    pub poll_floor: Duration,
    pub poll_ceiling: Duration,
    pub timeout: Duration,
}

impl Default for DeviceFlowOptions {
    fn default() -> Self {
        Self {
            client_name: CLIENT_NAME.into(),
            poll_floor: Duration::from_secs(2),
            poll_ceiling: Duration::from_secs(30),
            timeout: Duration::from_secs(600),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DeviceEvent {
    Auth(DeviceAuth),
    Transient(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LoginOutcome {
    Connected {
        entry_id: String,
        account_status: Option<AccountStatus>,
    },
    Denied,
    Expired,
    InvalidGrant,
    Cancelled,
}

fn clamp_interval(interval: Duration, options: &DeviceFlowOptions) -> Duration {
    interval.clamp(options.poll_floor, options.poll_ceiling)
}

/// Runs the full device flow synchronously (call it from a worker thread):
/// starts the sign-in, reports the code through `on_event`, polls with
/// backoff, honors `cancel`, enforces the code lifetime and stores the key
/// only in the encrypted Vault.
pub fn run_device_login(
    base_url: &str,
    vault: &VaultService,
    cancel: &AtomicBool,
    options: &DeviceFlowOptions,
    mut on_event: impl FnMut(DeviceEvent),
) -> Result<LoginOutcome, String> {
    if cancel.load(Ordering::SeqCst) {
        return Ok(LoginOutcome::Cancelled);
    }
    let start = device_start_at(base_url, &options.client_name)?;
    let started = Instant::now();
    let deadline = started
        + options
            .timeout
            .min(Duration::from_secs(start.auth.expires_in));
    let mut interval = clamp_interval(Duration::from_secs(start.auth.interval), options);
    on_event(DeviceEvent::Auth(start.auth.clone()));
    let device_code = start.device_code;
    loop {
        if cancel.load(Ordering::SeqCst) {
            return Ok(LoginOutcome::Cancelled);
        }
        if Instant::now() >= deadline {
            return Ok(LoginOutcome::Expired);
        }
        let sleep_until = (Instant::now() + interval).min(deadline);
        while Instant::now() < sleep_until {
            if cancel.load(Ordering::SeqCst) {
                return Ok(LoginOutcome::Cancelled);
            }
            let remaining = sleep_until.saturating_duration_since(Instant::now());
            std::thread::sleep(remaining.min(Duration::from_millis(100)));
        }
        if cancel.load(Ordering::SeqCst) {
            return Ok(LoginOutcome::Cancelled);
        }
        if Instant::now() >= deadline {
            return Ok(LoginOutcome::Expired);
        }
        match device_poll_at(base_url, &device_code, Duration::from_secs(20)) {
            Ok(PollStatus::Approved(approval)) => {
                let view = store_api_key(vault, approval.api_key.as_str(), None)?;
                return Ok(LoginOutcome::Connected {
                    entry_id: view.id,
                    account_status: approval.account_status,
                });
            }
            Ok(PollStatus::Pending) => {}
            Ok(PollStatus::SlowDown {
                interval: suggested,
            }) => {
                interval = match suggested.filter(|seconds| *seconds > 0) {
                    Some(seconds) => clamp_interval(Duration::from_secs(seconds), options),
                    None => clamp_interval(interval.mul_f64(1.5), options),
                };
            }
            Ok(PollStatus::Denied) => return Ok(LoginOutcome::Denied),
            Ok(PollStatus::Expired) => return Ok(LoginOutcome::Expired),
            Ok(PollStatus::InvalidGrant) => return Ok(LoginOutcome::InvalidGrant),
            Ok(PollStatus::Failed(message)) => return Err(message),
            Err(error) => {
                on_event(DeviceEvent::Transient(error));
                interval = clamp_interval(interval.mul_f64(1.5), options);
            }
        }
    }
}

/// Parses `GET /v1/models` into a [`Catalog`]: chat models only, preserving
/// `free_access` metadata and tool/vision/reasoning capabilities.
pub fn parse_catalog(bytes: &[u8]) -> Result<Catalog, String> {
    let value: Value = serde_json::from_slice(bytes)
        .map_err(|_| "Malibu returned an unreadable model catalog.".to_string())?;
    let rows = value["data"]
        .as_array()
        .or_else(|| value.as_array())
        .ok_or("Malibu did not return a model list (data[]).")?;
    let mut seen = HashSet::new();
    let mut models = Vec::new();
    for row in rows {
        if !row.is_object() {
            continue;
        }
        let Some(id) = row["id"]
            .as_str()
            .map(str::trim)
            .filter(|id| !id.is_empty())
        else {
            continue;
        };
        let modality = row["modality"].as_str().unwrap_or("chat");
        if modality != "chat" {
            continue;
        }
        if !seen.insert(id.to_owned()) {
            continue;
        }
        let caps = &row["capabilities"];
        let tools = caps["tools"]
            .as_bool()
            .or_else(|| row["tools"].as_bool())
            .unwrap_or(false);
        let reasoning = caps["reasoning"].as_bool().unwrap_or(false);
        let vision = caps["vision"].as_bool().unwrap_or(false);
        let context_window = row["max_context_tokens"]
            .as_u64()
            .or_else(|| row["context_length"].as_u64())
            .or_else(|| caps["max_context_tokens"].as_u64())
            .or_else(|| caps["context_length"].as_u64());
        let max_output_tokens = row["max_output_tokens"]
            .as_u64()
            .or_else(|| caps["max_output_tokens"].as_u64());
        let free = row
            .get("free_access")
            .filter(|free| free.is_object())
            .map(|free| FreeAccess {
                min_tier: free["min_tier"].as_str().unwrap_or("").to_owned(),
                requires: free["requires"].as_str().unwrap_or("").to_owned(),
                paid_alternative: free["paid_alternative"]
                    .as_str()
                    .map(str::trim)
                    .filter(|value| !value.is_empty())
                    .map(str::to_owned),
                expires_at: free["expires_at"]
                    .as_str()
                    .map(str::trim)
                    .filter(|value| !value.is_empty())
                    .map(str::to_owned),
            });
        let name = row["name"]
            .as_str()
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| display_name(id));
        models.push(Model {
            id: id.to_owned(),
            name,
            context_window,
            max_output_tokens,
            tools,
            reasoning,
            vision,
            free,
        });
    }
    Ok(Catalog {
        models,
        fetched_ms: crate::time::now_ms() as i64,
    })
}

/// Fetches the live Malibu catalog. The key stays in the Authorization header
/// and never appears in returned errors.
pub fn fetch_catalog_at(
    base_url: &str,
    api_key: Option<&str>,
    timeout: Duration,
) -> Result<Catalog, String> {
    let base = base_url.trim_end_matches('/');
    let url = format!("{base}/models");
    let agent = http_agent(timeout);
    let mut request = agent.get(&url).set("Accept", "application/json");
    if let Some(key) = api_key.map(str::trim).filter(|key| !key.is_empty()) {
        request = request.set("Authorization", &format!("Bearer {key}"));
    }
    let response = match request.call() {
        Ok(response) => response,
        Err(ureq::Error::Status(status, response)) => {
            let body = read_bounded(response, MAX_ERROR_BODY).unwrap_or_default();
            return Err(match status {
                401 | 403 => format!(
                    "Malibu rejected the API key (HTTP {status}). Reconnect Malibu to sign in again."
                ),
                429 => "Malibu is rate limiting model discovery (HTTP 429). Try again shortly."
                    .into(),
                500..=599 => format!(
                    "Malibu is temporarily unavailable (HTTP {status}). Try again shortly."
                ),
                _ => http_error("Malibu could not list models", status, &body),
            });
        }
        Err(ureq::Error::Transport(error)) => return Err(offline_error(&error)),
    };
    let bytes = read_bounded(response, MAX_HTTP_BYTES)?;
    parse_catalog(&bytes)
}

pub fn fetch_catalog(api_key: Option<&str>) -> Result<Catalog, String> {
    fetch_catalog_at(BASE_URL, api_key, CATALOG_TIMEOUT)
}

/// Finds the Vault entry holding the Malibu key by its fixed name or tag.
pub fn find_vault_entry(service: &VaultService) -> Result<Option<EntryView>, String> {
    let entries = service.list(None, None, None)?;
    if let Some(entry) = entries.iter().find(|entry| entry.name == VAULT_ENTRY_NAME) {
        return Ok(Some(entry.clone()));
    }
    let mut tagged: Vec<EntryView> = entries
        .into_iter()
        .filter(|entry| {
            entry
                .tags
                .iter()
                .any(|tag| tag.eq_ignore_ascii_case(VAULT_TAG))
        })
        .collect();
    match tagged.len() {
        0 => Ok(None),
        _ => Ok(Some(tagged.remove(0))),
    }
}

/// Saves or replaces the Malibu key in the encrypted Vault. Updates the
/// existing entry on reconnect so repeated sign-ins never duplicate it.
pub fn store_api_key(
    service: &VaultService,
    key: &str,
    existing_id: Option<&str>,
) -> Result<EntryView, String> {
    let key = key.trim();
    if key.is_empty() {
        return Err("Malibu returned an empty API key.".into());
    }
    let input = |value: Option<String>| EntryInput {
        name: VAULT_ENTRY_NAME.into(),
        kind: EntryKind::ApiKey,
        value,
        notes: "Malibu sign-in key stored by Native Code.".into(),
        tags: vec![VAULT_TAG.into()],
        scope: Scope::Global,
    };
    if let Some(id) = existing_id.map(str::trim).filter(|id| !id.is_empty()) {
        let exists = service.peek(id).is_ok()
            || service
                .list(None, None, None)?
                .iter()
                .any(|entry| entry.id == id);
        if exists {
            return service.update_entry(id, input(Some(key.to_owned())));
        }
    }
    if let Some(existing) = find_vault_entry(service)? {
        return service.update_entry(&existing.id, input(Some(key.to_owned())));
    }
    service.add_entry(input(Some(key.to_owned())))
}

/// Reads the Malibu key from the Vault without revealing it to callers that
/// only need to make an HTTP request.
pub fn read_api_key(
    service: &VaultService,
    entry_id: Option<&str>,
) -> Result<Option<Zeroizing<String>>, String> {
    let id = if let Some(id) = entry_id.map(str::trim).filter(|id| !id.is_empty()) {
        if service.peek(id).is_ok() {
            Some(id.to_owned())
        } else {
            find_vault_entry(service)?.map(|entry| entry.id)
        }
    } else {
        find_vault_entry(service)?.map(|entry| entry.id)
    };
    let Some(id) = id else {
        return Ok(None);
    };
    let value = service.peek(&id)?;
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    Ok(Some(Zeroizing::new(trimmed.to_owned())))
}

/// Removes the Malibu key from the Vault; returns whether an entry existed.
pub fn delete_api_key(service: &VaultService, entry_id: Option<&str>) -> Result<bool, String> {
    let id = if let Some(id) = entry_id.map(str::trim).filter(|id| !id.is_empty()) {
        if service.peek(id).is_ok() {
            Some(id.to_owned())
        } else {
            find_vault_entry(service)?.map(|entry| entry.id)
        }
    } else {
        find_vault_entry(service)?.map(|entry| entry.id)
    };
    let Some(id) = id else {
        return Ok(false);
    };
    service.delete_entry(&id)?;
    Ok(true)
}

/// Injects the Vault-held key into a Pi/omp child process environment. When
/// the Vault is unavailable or has no entry the process environment is left
/// untouched, so a shell-provided `MALIBU_API_KEY` keeps working.
pub fn apply_harness_env(command: &mut Command) {
    let Some(service) = crate::vault::global() else {
        return;
    };
    let Ok(Some(key)) = read_api_key(&service, None) else {
        return;
    };
    inject_env(command, Some(key.as_str()));
}

fn inject_env(command: &mut Command, key: Option<&str>) {
    if let Some(key) = key.map(str::trim).filter(|key| !key.is_empty()) {
        command.env(ENV_VAR, key);
    }
}

/// Non-secret connection state persisted in `<data>/malibu.json`. Never holds
/// the API key.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct ConnectionState {
    pub version: u32,
    pub vault_entry_id: Option<String>,
    pub selected_model: Option<String>,
    pub account_status: Option<AccountStatus>,
    pub catalog: Option<Catalog>,
    pub pi_config_initialized: bool,
    pub pi_provider_preexisting: bool,
    pub updated_ms: i64,
}

impl Default for ConnectionState {
    fn default() -> Self {
        Self {
            version: STATE_VERSION,
            vault_entry_id: None,
            selected_model: None,
            account_status: None,
            catalog: None,
            pi_config_initialized: false,
            pi_provider_preexisting: false,
            updated_ms: 0,
        }
    }
}

pub fn state_path(root: &Path) -> PathBuf {
    root.join(STATE_FILE)
}

pub fn load_state(root: &Path) -> Result<ConnectionState, String> {
    let path = state_path(root);
    let bytes = match std::fs::read(&path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(ConnectionState::default());
        }
        Err(error) => return Err(format!("Cannot read {}: {error}", path.display())),
    };
    if bytes.len() as u64 > MAX_STATE_BYTES {
        return Err(format!(
            "{} is larger than {} KiB; refusing to load it.",
            path.display(),
            MAX_STATE_BYTES / 1024
        ));
    }
    let text =
        String::from_utf8(bytes).map_err(|_| format!("{} is not valid UTF-8.", path.display()))?;
    let text = text.trim_start_matches('\u{feff}');
    let state: ConnectionState = serde_json::from_str(text)
        .map_err(|error| format!("Invalid {}: {error}", path.display()))?;
    if state.version != STATE_VERSION {
        return Err(format!(
            "{} uses unsupported version {}; this build supports version {STATE_VERSION}.",
            path.display(),
            state.version
        ));
    }
    Ok(state)
}

pub fn save_state(root: &Path, state: &ConnectionState) -> Result<(), String> {
    let mut copy = state.clone();
    copy.version = STATE_VERSION;
    copy.updated_ms = crate::time::now_ms() as i64;
    let mut text = serde_json::to_string_pretty(&copy).map_err(|error| error.to_string())?;
    text.push('\n');
    atomic_write(&state_path(root), &text)
}

fn atomic_write(path: &Path, text: &str) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("Cannot create {}: {error}", parent.display()))?;
    }
    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("malibu");
    let temporary = path.with_file_name(format!("{file_name}.native-code.tmp"));
    {
        use std::io::Write;
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options
            .open(&temporary)
            .map_err(|error| format!("Cannot write {}: {error}", temporary.display()))?;
        file.write_all(text.as_bytes())
            .map_err(|error| format!("Cannot write {}: {error}", temporary.display()))?;
        file.sync_all()
            .map_err(|error| format!("Cannot sync {}: {error}", temporary.display()))?;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&temporary, std::fs::Permissions::from_mode(0o600));
    }
    std::fs::rename(&temporary, path)
        .map_err(|error| format!("Cannot replace {}: {error}", path.display()))?;
    Ok(())
}

/// Resolves Pi's agent directory using Pi's own override semantics
/// (`PI_CODING_AGENT_DIR`, absolute or `~`-prefixed) or `~/.pi/agent`.
pub fn pi_agent_dir() -> Result<PathBuf, String> {
    if let Some(value) = std::env::var_os("PI_CODING_AGENT_DIR").filter(|value| !value.is_empty()) {
        let path = PathBuf::from(value);
        if let Ok(suffix) = path.strip_prefix("~") {
            let home = crate::accounts::home()
                .ok_or("Could not find the home directory for PI_CODING_AGENT_DIR.")?;
            return Ok(home.join(suffix));
        }
        if !path.is_absolute() {
            return Err("PI_CODING_AGENT_DIR must be an absolute path.".into());
        }
        return Ok(path);
    }
    crate::accounts::home()
        .map(|home| home.join(".pi").join("agent"))
        .ok_or_else(|| "Could not find the home directory for Pi configuration.".into())
}

pub fn pi_models_path() -> Result<PathBuf, String> {
    Ok(pi_agent_dir()?.join("models.json"))
}

/// The JSON provider block written under `providers.malibu` in Pi's
/// `models.json`. `apiKey` interpolates `$MALIBU_API_KEY`; the secret itself
/// never lands in the file.
pub fn harness_provider_json(catalog: &Catalog) -> Value {
    let models: Vec<Value> = catalog
        .harness_models()
        .into_iter()
        .map(|model| {
            let mut object = Map::new();
            object.insert("id".into(), Value::String(model.id.clone()));
            object.insert("name".into(), Value::String(model.name.clone()));
            object.insert("reasoning".into(), Value::Bool(model.reasoning));
            let mut input = vec![Value::String("text".into())];
            if model.vision {
                input.push(Value::String("image".into()));
            }
            object.insert("input".into(), Value::Array(input));
            object.insert(
                "contextWindow".into(),
                Value::from(
                    model
                        .context_window
                        .unwrap_or(131_072)
                        .clamp(4_096, 2_000_000),
                ),
            );
            object.insert(
                "maxTokens".into(),
                Value::from(
                    model
                        .max_output_tokens
                        .unwrap_or(16_384)
                        .clamp(512, 131_072),
                ),
            );
            if model.free.is_some() {
                object.insert(
                    "cost".into(),
                    json!({ "input": 0.0, "output": 0.0, "cacheRead": 0.0, "cacheWrite": 0.0 }),
                );
            }
            Value::Object(object)
        })
        .collect();
    json!({
        "name": "Malibu",
        "baseUrl": BASE_URL,
        "apiKey": format!("${ENV_VAR}"),
        "api": "openai-completions",
        "authHeader": true,
        "compat": {
            "supportsStore": false,
            "supportsDeveloperRole": false,
            "supportsReasoningEffort": true,
            "supportsUsageInStreaming": true,
            "maxTokensField": "max_tokens",
            "thinkingFormat": "openai",
            "requiresReasoningContentOnAssistantMessages": true
        },
        "models": models
    })
}

fn merge_pi_config_text(
    existing: Option<&str>,
    catalog: &Catalog,
) -> Result<(String, bool), String> {
    let mut root: Value = match existing {
        None => json!({}),
        Some(text) if text.trim().is_empty() => json!({}),
        Some(text) => serde_json::from_str(text).map_err(|error| {
            format!("Pi configuration is not valid JSON; left it untouched ({error}).")
        })?,
    };
    let object = root
        .as_object_mut()
        .ok_or("Pi configuration root is not a JSON object; left it untouched.")?;
    if !object.contains_key("$schema") {
        object.insert(
            "$schema".into(),
            Value::String("https://pi.dev/schemas/models.schema.json".into()),
        );
    }
    if !object.contains_key("providers") {
        object.insert("providers".into(), json!({}));
    }
    let providers = object
        .get_mut("providers")
        .and_then(Value::as_object_mut)
        .ok_or("Pi configuration 'providers' is not a JSON object; left it untouched.")?;
    let generated = harness_provider_json(catalog);
    let generated_models = generated["models"].as_array().cloned().unwrap_or_default();
    match providers.get_mut(HARNESS_PROVIDER) {
        Some(Value::Object(existing_provider)) => {
            let existing_models = existing_provider
                .get("models")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            if let Some(generated_object) = generated.as_object() {
                for (key, value) in generated_object {
                    if key == "models" {
                        continue;
                    }
                    if key == "compat" {
                        match existing_provider
                            .get_mut("compat")
                            .and_then(Value::as_object_mut)
                        {
                            Some(compat) => {
                                if let Some(generated_compat) = value.as_object() {
                                    for (name, value) in generated_compat {
                                        compat.insert(name.clone(), value.clone());
                                    }
                                }
                            }
                            None => {
                                existing_provider.insert(key.clone(), value.clone());
                            }
                        }
                    } else {
                        existing_provider.insert(key.clone(), value.clone());
                    }
                }
            }
            let live_free: HashSet<String> = generated_models
                .iter()
                .filter_map(|model| model["id"].as_str())
                .filter(|id| id.ends_with("-free"))
                .map(str::to_owned)
                .collect();
            let mut merged: Vec<Value> = Vec::new();
            let mut seen: HashSet<String> = HashSet::new();
            for generated_model in &generated_models {
                let id = generated_model["id"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned();
                if id.is_empty() || !seen.insert(id.clone()) {
                    continue;
                }
                let base = existing_models
                    .iter()
                    .find(|model| model.get("id").and_then(Value::as_str) == Some(id.as_str()))
                    .and_then(Value::as_object)
                    .cloned();
                let mut merged_model = base.unwrap_or_default();
                if let Some(generated_object) = generated_model.as_object() {
                    for (key, value) in generated_object {
                        merged_model.insert(key.clone(), value.clone());
                    }
                }
                merged.push(Value::Object(merged_model));
            }
            for model in existing_models {
                let Some(id) = model.get("id").and_then(Value::as_str) else {
                    continue;
                };
                if id.is_empty() || seen.contains(id) {
                    continue;
                }
                if id.ends_with("-free") && !live_free.contains(id) {
                    continue;
                }
                seen.insert(id.to_owned());
                merged.push(model);
            }
            existing_provider.insert("models".into(), Value::Array(merged));
        }
        Some(_) => {
            return Err(
                "Pi configuration 'providers.malibu' is not a JSON object; left it untouched."
                    .into(),
            );
        }
        None => {
            providers.insert(HARNESS_PROVIDER.into(), generated);
        }
    }
    let mut text = serde_json::to_string_pretty(&root).map_err(|error| error.to_string())?;
    text.push('\n');
    let changed = existing.map(|raw| raw != text).unwrap_or(true);
    Ok((text, changed))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HarnessWrite {
    pub path: PathBuf,
    pub changed: bool,
    pub backup: Option<PathBuf>,
    pub pre_existing_provider: bool,
}

fn backup_path(path: &Path) -> PathBuf {
    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("models.json");
    path.with_file_name(format!("{file_name}.native-code.bak"))
}

fn read_config(path: &Path) -> Result<Option<String>, String> {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(format!("Cannot read {}: {error}", path.display())),
    };
    if bytes.len() as u64 > MAX_CONFIG_BYTES {
        return Err(format!(
            "{} is larger than {} KiB; left it untouched.",
            path.display(),
            MAX_CONFIG_BYTES / 1024
        ));
    }
    String::from_utf8(bytes)
        .map(Some)
        .map_err(|_| format!("{} is not valid UTF-8; left it untouched.", path.display()))
}

/// Idempotently merges the `malibu` provider into Pi's `models.json`. Other
/// providers, top-level keys and existing custom models are preserved; the
/// original file is backed up once as `models.json.native-code.bak`; an
/// invalid file is never rewritten.
pub fn write_pi_config(path: &Path, catalog: &Catalog) -> Result<HarnessWrite, String> {
    let existing = read_config(path)?;
    let pre_existing_provider = existing
        .as_deref()
        .and_then(|text| serde_json::from_str::<Value>(text).ok())
        .and_then(|value| {
            value
                .get("providers")
                .and_then(Value::as_object)
                .map(|providers| providers.contains_key(HARNESS_PROVIDER))
        })
        .unwrap_or(false);
    let (text, changed) = merge_pi_config_text(existing.as_deref(), catalog)?;
    if !changed {
        return Ok(HarnessWrite {
            path: path.to_path_buf(),
            changed: false,
            backup: None,
            pre_existing_provider,
        });
    }
    let mut backup = None;
    if let Some(raw) = &existing {
        let backup_file = backup_path(path);
        if !backup_file.exists() {
            if let Some(parent) = backup_file.parent() {
                std::fs::create_dir_all(parent)
                    .map_err(|error| format!("Cannot create {}: {error}", parent.display()))?;
            }
            std::fs::write(&backup_file, raw)
                .map_err(|error| format!("Cannot write {}: {error}", backup_file.display()))?;
            backup = Some(backup_file);
        }
    }
    atomic_write(path, &text)?;
    Ok(HarnessWrite {
        path: path.to_path_buf(),
        changed: true,
        backup,
        pre_existing_provider,
    })
}

/// Removes only the `providers.malibu` block from Pi's `models.json` (used on
/// disconnect when Native Code created it). Returns whether the file changed.
pub fn remove_pi_provider(path: &Path) -> Result<bool, String> {
    let Some(existing) = read_config(path)? else {
        return Ok(false);
    };
    let Ok(mut root) = serde_json::from_str::<Value>(&existing) else {
        return Ok(false);
    };
    let Some(object) = root.as_object_mut() else {
        return Ok(false);
    };
    let changed = {
        let Some(providers) = object.get_mut("providers").and_then(Value::as_object_mut) else {
            return Ok(false);
        };
        if providers.remove(HARNESS_PROVIDER).is_none() {
            return Ok(false);
        }
        if providers.is_empty() {
            object.remove("providers");
        }
        true
    };
    if !changed {
        return Ok(false);
    }
    let mut text = serde_json::to_string_pretty(&root).map_err(|error| error.to_string())?;
    text.push('\n');
    if text == existing {
        return Ok(false);
    }
    atomic_write(path, &text)?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vault::KeyMode;
    use std::{
        io::Write as _,
        net::TcpListener,
        sync::{
            atomic::{AtomicBool, AtomicUsize, Ordering},
            Arc, Mutex,
        },
        thread,
    };

    #[derive(Clone, Debug)]
    struct Recorded {
        method: String,
        path: String,
        head: String,
        body: String,
    }

    struct Mock {
        base: String,
        stop: Arc<AtomicBool>,
        handle: Option<thread::JoinHandle<()>>,
        requests: Arc<Mutex<Vec<Recorded>>>,
        polls: Arc<AtomicUsize>,
    }

    impl Mock {
        fn start(
            handler: impl Fn(usize, &str, &str, &str) -> (u16, String) + Send + Sync + 'static,
        ) -> Self {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let addr = listener.local_addr().unwrap();
            listener.set_nonblocking(true).unwrap();
            let stop = Arc::new(AtomicBool::new(false));
            let stop_thread = stop.clone();
            let requests = Arc::new(Mutex::new(Vec::new()));
            let requests_thread = requests.clone();
            let polls = Arc::new(AtomicUsize::new(0));
            let polls_thread = polls.clone();
            let handler = Arc::new(handler);
            let handle = thread::spawn(move || {
                let mut counter = 0usize;
                while !stop_thread.load(Ordering::SeqCst) {
                    let (mut stream, _) = match listener.accept() {
                        Ok(pair) => pair,
                        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                            thread::sleep(Duration::from_millis(2));
                            continue;
                        }
                        Err(_) => break,
                    };
                    let _ = stream.set_nonblocking(false);
                    let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
                    let mut buffer = Vec::new();
                    let mut chunk = [0u8; 4096];
                    loop {
                        match stream.read(&mut chunk) {
                            Ok(0) => break,
                            Ok(n) => {
                                buffer.extend_from_slice(&chunk[..n]);
                                if let Some(pos) =
                                    buffer.windows(4).position(|window| window == b"\r\n\r\n")
                                {
                                    let head = String::from_utf8_lossy(&buffer[..pos]).to_string();
                                    let content_length = head
                                        .lines()
                                        .find_map(|line| {
                                            line.split_once(':').and_then(|(name, value)| {
                                                name.eq_ignore_ascii_case("content-length")
                                                    .then(|| value.trim().parse::<usize>().ok())
                                            })
                                        })
                                        .flatten()
                                        .unwrap_or(0);
                                    if buffer.len() >= pos + 4 + content_length {
                                        break;
                                    }
                                }
                            }
                            Err(_) => break,
                        }
                    }
                    let text = String::from_utf8_lossy(&buffer).to_string();
                    let (head, body) = text.split_once("\r\n\r\n").unwrap_or((&text, ""));
                    let mut parts = head.lines().next().unwrap_or("").split_whitespace();
                    let method = parts.next().unwrap_or("").to_string();
                    let path = parts.next().unwrap_or("").to_string();
                    counter += 1;
                    if path.ends_with("/auth/device/poll") {
                        polls_thread.fetch_add(1, Ordering::SeqCst);
                    }
                    requests_thread.lock().unwrap().push(Recorded {
                        method: method.clone(),
                        path: path.clone(),
                        head: head.to_string(),
                        body: body.to_string(),
                    });
                    let (status, reply) = handler(counter, &method, &path, body);
                    let response = format!(
                        "HTTP/1.1 {status} Test\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}",
                        reply.len()
                    );
                    let _ = stream.write_all(response.as_bytes());
                    let _ = stream.flush();
                }
            });
            Self {
                base: format!("http://{addr}/v1"),
                stop,
                handle: Some(handle),
                requests,
                polls,
            }
        }
        fn requests(&self) -> Vec<Recorded> {
            self.requests.lock().unwrap().clone()
        }
    }

    impl Drop for Mock {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::SeqCst);
            if let Some(handle) = self.handle.take() {
                let _ = handle.join();
            }
        }
    }

    fn test_vault() -> (tempfile::TempDir, VaultService) {
        let dir = tempfile::tempdir().unwrap();
        let service = VaultService::start(dir.path().join("vault")).unwrap();
        service
            .initialize(KeyMode::Passphrase, Some("fixture-passphrase"))
            .unwrap();
        (dir, service)
    }

    fn fast_options() -> DeviceFlowOptions {
        DeviceFlowOptions {
            client_name: CLIENT_NAME.into(),
            poll_floor: Duration::from_millis(5),
            poll_ceiling: Duration::from_millis(20),
            timeout: Duration::from_secs(5),
        }
    }

    fn device_start_reply(interval: u64) -> (u16, String) {
        (
            200,
            json!({
                "device_code": "mdc_fixture_device_code",
                "user_code": "BCDF-GHJK",
                "verification_uri": CONNECT_URL,
                "verification_uri_complete": format!("{CONNECT_URL}?code=BCDF-GHJK&ref={REFERRAL_REF}"),
                "expires_in": 600,
                "interval": interval
            })
            .to_string(),
        )
    }

    fn approved_reply() -> (u16, String) {
        (
            200,
            json!({
                "api_key": "mp_fixture_secret_123456",
                "token_type": "Bearer",
                "key_prefix": "mp_fixtu",
                "account_status": {"funded": false, "plan_tier": "", "unlimited_active": false}
            })
            .to_string(),
        )
    }

    fn catalog_fixture() -> Catalog {
        let body = json!({
            "object": "list",
            "data": [
                {
                    "id": "deepseek-v4.1-flash-1214-free",
                    "object": "model",
                    "modality": "chat",
                    "capabilities": {"tools": true, "reasoning": true, "vision": true, "context_length": 1048576, "max_output_tokens": 131072},
                    "max_context_tokens": 1048576,
                    "free_access": {"min_tier": "entry_paid", "requires": "active_paid_subscription_or_deposit", "paid_alternative": "deepseek-v4.1-flash-1214"}
                },
                {
                    "id": "deepseek-v4.1-flash-1214-uncensored-free",
                    "object": "model",
                    "modality": "chat",
                    "capabilities": {"tools": true, "reasoning": true, "vision": true, "context_length": 131072, "max_output_tokens": 65536},
                    "free_access": {"min_tier": "pro_plus", "requires": "pro_max_or_unlimited_subscription", "paid_alternative": "deepseek-v4.1-flash-1214-uncensored"}
                },
                {
                    "id": "gpt-6-luna-free",
                    "object": "model",
                    "modality": "chat",
                    "capabilities": {"tools": true, "reasoning": true, "vision": false, "context_length": 131072, "max_output_tokens": 32768},
                    "max_context_tokens": 131072,
                    "free_access": {"min_tier": "test_drive", "requires": "verified_account", "paid_alternative": "gpt-6-luna"}
                },
                {
                    "id": "deepseek-v4.1-flash-1214",
                    "object": "model",
                    "modality": "chat",
                    "capabilities": {"tools": true, "reasoning": true, "vision": true, "context_length": 1048576, "max_output_tokens": 131072}
                },
                {
                    "id": "glm-5.3-flash-uncensored",
                    "object": "model",
                    "modality": "chat",
                    "capabilities": {"tools": true, "reasoning": true, "vision": false, "context_length": 200000, "max_output_tokens": 65536}
                },
                {
                    "id": "gpt-image-2",
                    "object": "model",
                    "modality": "image",
                    "capabilities": {"image_generation": true}
                }
            ]
        })
        .to_string();
        parse_catalog(body.as_bytes()).unwrap()
    }

    #[test]
    fn device_login_polls_with_backoff_and_stores_only_in_vault() {
        let (_dir, vault) = test_vault();
        let mock = Mock::start(|index, method, path, body| match path {
            "/v1/auth/device/start" => {
                assert_eq!(method, "POST");
                let value: Value = serde_json::from_str(body).unwrap();
                assert_eq!(value["client_name"], CLIENT_NAME);
                assert_eq!(value["ref"], REFERRAL_REF);
                device_start_reply(0)
            }
            "/v1/auth/device/poll" => {
                let value: Value = serde_json::from_str(body).unwrap();
                assert_eq!(value["device_code"], "mdc_fixture_device_code");
                match index {
                    2 => (400, json!({"error": "authorization_pending"}).to_string()),
                    3 => (
                        400,
                        json!({"error": "slow_down", "interval": 0}).to_string(),
                    ),
                    _ => approved_reply(),
                }
            }
            _ => (404, "{}".into()),
        });
        let cancel = AtomicBool::new(false);
        let mut events = Vec::new();
        let outcome = run_device_login(&mock.base, &vault, &cancel, &fast_options(), |event| {
            events.push(event)
        })
        .unwrap();
        let (entry_id, account_status) = match outcome {
            LoginOutcome::Connected {
                entry_id,
                account_status,
            } => (entry_id, account_status),
            other => panic!("unexpected outcome: {other:?}"),
        };
        assert_eq!(mock.polls.load(Ordering::SeqCst), 3);
        assert!(matches!(
            events.first(),
            Some(DeviceEvent::Auth(auth)) if auth.user_code == "BCDF-GHJK"
                && auth.open_url().contains("code=BCDF-GHJK")
                && auth.open_url().ends_with("&ref=nativecode")
        ));
        let status = account_status.unwrap();
        assert_eq!(status.tier(), Tier::TestDrive);
        let entries = vault.list(None, None, None).unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].id, entry_id);
        assert_eq!(entries[0].name, VAULT_ENTRY_NAME);
        assert!(entries[0].tags.iter().any(|tag| tag == VAULT_TAG));
        assert!(!serde_json::to_string(&entries)
            .unwrap()
            .contains("mp_fixture_secret"));
        assert_eq!(
            vault.peek(&entry_id).unwrap().as_str(),
            "mp_fixture_secret_123456"
        );
        // Reconnecting replaces the entry instead of duplicating it.
        let updated = store_api_key(&vault, "mp_fixture_secret_replaced", None).unwrap();
        assert_eq!(updated.id, entry_id);
        assert_eq!(vault.list(None, None, None).unwrap().len(), 1);
        assert_eq!(
            vault.peek(&updated.id).unwrap().as_str(),
            "mp_fixture_secret_replaced"
        );
        // Metadata and debug output never contain the secret.
        let approval = DeviceApproval::new(
            Zeroizing::new("mp_fixture_secret".into()),
            Some("mp_fixtu".into()),
            None,
        );
        assert!(!format!("{approval:?}").contains("mp_fixture_secret"));
        let requests = mock.requests();
        assert!(requests.iter().any(|request| {
            request.method == "POST"
                && request.path == "/v1/auth/device/start"
                && request.body.contains(CLIENT_NAME)
        }));
        assert!(requests.iter().any(|request| {
            request.method == "POST"
                && request.path == "/v1/auth/device/poll"
                && request.body.contains("mdc_fixture_device_code")
        }));
    }

    #[test]
    fn device_poll_terminal_states_map_to_recoverable_outcomes() {
        for (code, expected) in [
            ("access_denied", LoginOutcome::Denied),
            ("expired_token", LoginOutcome::Expired),
            ("invalid_grant", LoginOutcome::InvalidGrant),
        ] {
            let (_dir, vault) = test_vault();
            let code = code.to_owned();
            let mock = Mock::start(move |_index, _method, path, _body| match path {
                "/v1/auth/device/start" => device_start_reply(0),
                "/v1/auth/device/poll" => (400, json!({"error": code}).to_string()),
                _ => (404, "{}".into()),
            });
            let cancel = AtomicBool::new(false);
            let outcome =
                run_device_login(&mock.base, &vault, &cancel, &fast_options(), |_| {}).unwrap();
            assert_eq!(outcome, expected);
            assert!(vault.list(None, None, None).unwrap().is_empty());
        }
    }

    #[test]
    fn device_login_retries_transient_errors_then_succeeds() {
        let (_dir, vault) = test_vault();
        let mock = Mock::start(|index, _method, path, _body| match path {
            "/v1/auth/device/start" => device_start_reply(0),
            "/v1/auth/device/poll" => match index {
                2 => (503, json!({"error": "unavailable"}).to_string()),
                3 => (400, json!({"error": "authorization_pending"}).to_string()),
                _ => approved_reply(),
            },
            _ => (404, "{}".into()),
        });
        let cancel = AtomicBool::new(false);
        let mut events = Vec::new();
        let outcome = run_device_login(&mock.base, &vault, &cancel, &fast_options(), |event| {
            events.push(event)
        })
        .unwrap();
        assert!(matches!(outcome, LoginOutcome::Connected { .. }));
        assert!(
            events
                .iter()
                .any(|event| matches!(event, DeviceEvent::Transient(message) if message.contains("temporarily unavailable")))
        );
    }

    #[test]
    fn device_login_timeout_and_cancel_are_bounded() {
        let (_dir, vault) = test_vault();
        let mock = Mock::start(|_index, _method, path, _body| match path {
            "/v1/auth/device/start" => device_start_reply(0),
            "/v1/auth/device/poll" => (400, json!({"error": "authorization_pending"}).to_string()),
            _ => (404, "{}".into()),
        });
        let cancel = AtomicBool::new(false);
        let options = DeviceFlowOptions {
            timeout: Duration::from_millis(60),
            ..fast_options()
        };
        let started = Instant::now();
        let outcome = run_device_login(&mock.base, &vault, &cancel, &options, |_| {}).unwrap();
        assert_eq!(outcome, LoginOutcome::Expired);
        assert!(started.elapsed() < Duration::from_secs(2));

        // Cancelling from the Auth event stops before the first poll.
        let polls_before = mock.polls.load(Ordering::SeqCst);
        let cancel = AtomicBool::new(false);
        let outcome = run_device_login(&mock.base, &vault, &cancel, &fast_options(), |event| {
            if matches!(event, DeviceEvent::Auth(_)) {
                cancel.store(true, Ordering::SeqCst);
            }
        })
        .unwrap();
        assert_eq!(outcome, LoginOutcome::Cancelled);
        assert_eq!(mock.polls.load(Ordering::SeqCst), polls_before);
    }

    #[test]
    fn offline_device_start_is_clear_and_never_hides_network_failures() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        drop(listener);
        let error = device_start_at(&format!("http://{addr}/v1"), CLIENT_NAME).unwrap_err();
        assert!(error.starts_with("Offline: cannot reach Malibu"), "{error}");
        assert!(!error.contains("mp_"));
    }

    #[test]
    fn catalog_parses_free_access_and_selects_tier_defaults() {
        let catalog = catalog_fixture();
        assert_eq!(catalog.models.len(), 5, "image models are skipped");
        let free = catalog.free_models();
        let ids: Vec<&str> = free.iter().map(|model| model.id.as_str()).collect();
        assert_eq!(
            ids,
            vec![
                "gpt-6-luna-free",
                "deepseek-v4.1-flash-1214-free",
                "deepseek-v4.1-flash-1214-uncensored-free"
            ]
        );
        let luna = catalog.find("gpt-6-luna-free").unwrap();
        let luna_free = luna.free.as_ref().unwrap();
        assert_eq!(luna_free.min_tier, "test_drive");
        assert_eq!(luna_free.requires, "verified_account");
        assert_eq!(luna_free.paid_alternative.as_deref(), Some("gpt-6-luna"));
        assert_eq!(luna.context_window, Some(131_072));
        assert_eq!(luna.max_output_tokens, Some(32_768));
        assert!(luna.tools && luna.reasoning && !luna.vision);

        let deepseek = catalog.find("deepseek-v4.1-flash-1214-free").unwrap();
        let deepseek_free = deepseek.free.as_ref().unwrap();
        assert_eq!(deepseek_free.tier(), Some(Tier::EntryPaid));
        assert!(deepseek_free.is_available(Tier::EntryPaid));
        assert!(!deepseek_free.is_available(Tier::TestDrive));
        assert!(deepseek_free.unlock_hint().contains("$5+"));
        let pro = catalog
            .find("deepseek-v4.1-flash-1214-uncensored-free")
            .unwrap()
            .free
            .as_ref()
            .unwrap();
        assert_eq!(pro.tier(), Some(Tier::ProPlus));
        assert!(pro.unlock_hint().contains("Pro, Max or Unlimited"));
        assert!(!pro.is_available(Tier::EntryPaid));

        // New verified signup / unknown tier → active gpt-6-luna-free route.
        assert_eq!(
            catalog.default_free(None).as_deref(),
            Some("gpt-6-luna-free")
        );
        assert_eq!(
            catalog
                .default_free(Some(&AccountStatus::default()))
                .as_deref(),
            Some("gpt-6-luna-free")
        );
        // Entry Paid and Pro & Up → deepseek free when available.
        let entry = AccountStatus {
            funded: true,
            ..Default::default()
        };
        assert_eq!(entry.tier(), Tier::EntryPaid);
        assert_eq!(
            catalog.default_free(Some(&entry)).as_deref(),
            Some("deepseek-v4.1-flash-1214-free")
        );
        let pro_account = AccountStatus {
            plan_tier: "pro".into(),
            ..Default::default()
        };
        assert_eq!(pro_account.tier(), Tier::ProPlus);
        assert_eq!(
            catalog.default_free(Some(&pro_account)).as_deref(),
            Some("deepseek-v4.1-flash-1214-free")
        );
        let unlimited = AccountStatus {
            unlimited_active: true,
            ..Default::default()
        };
        assert_eq!(unlimited.tier(), Tier::ProPlus);
        assert_eq!(
            AccountStatus {
                plan_tier: "starter".into(),
                ..Default::default()
            }
            .tier(),
            Tier::EntryPaid
        );
        assert_eq!(
            AccountStatus {
                plan_tier: "builder".into(),
                ..Default::default()
            }
            .tier(),
            Tier::EntryPaid
        );

        // Availability and usability reflect the account tier.
        assert!(catalog.is_usable("gpt-6-luna-free", Some(&AccountStatus::default())));
        assert!(!catalog.is_usable(
            "deepseek-v4.1-flash-1214-free",
            Some(&AccountStatus::default())
        ));
        assert!(!catalog.is_usable(
            "deepseek-v4.1-flash-1214-uncensored-free",
            Some(&AccountStatus::default())
        ));
        assert!(catalog.is_usable("deepseek-v4.1-flash-1214-free", Some(&entry)));
        assert!(catalog.is_usable("deepseek-v4.1-flash-1214", Some(&AccountStatus::default())));

        // Harness models: all free routes first, then curated paid models.
        let harness: Vec<&str> = catalog
            .harness_models()
            .iter()
            .map(|model| model.id.as_str())
            .collect();
        assert_eq!(
            harness,
            vec![
                "gpt-6-luna-free",
                "deepseek-v4.1-flash-1214-free",
                "deepseek-v4.1-flash-1214-uncensored-free",
                "deepseek-v4.1-flash-1214",
                "glm-5.3-flash-uncensored"
            ]
        );
    }

    #[test]
    fn catalog_default_falls_back_when_routes_rotate() {
        // Only a pro_plus free route exists: a Test Drive account still gets a
        // visible default (the UI marks it locked).
        let body = json!({"data": [{
            "id": "deepseek-v4.1-flash-1214-uncensored-free",
            "capabilities": {"tools": true, "context_length": 131072},
            "free_access": {"min_tier": "pro_plus", "requires": "pro_max_or_unlimited_subscription"}
        }]});
        let catalog = parse_catalog(body.to_string().as_bytes()).unwrap();
        assert_eq!(
            catalog
                .default_free(Some(&AccountStatus::default()))
                .as_deref(),
            Some("deepseek-v4.1-flash-1214-uncensored-free")
        );
        // A retired route and the active one both advertised at test_drive:
        // the preferred offline fallback is gpt-6-luna-free regardless of order.
        let body = json!({"data": [
            {
                "id": "glm-5.3-flash-free",
                "capabilities": {"tools": true},
                "free_access": {"min_tier": "test_drive", "requires": "verified_account"}
            },
            {
                "id": "gpt-6-luna-free",
                "capabilities": {"tools": true},
                "free_access": {"min_tier": "test_drive", "requires": "verified_account"}
            }
        ]});
        let catalog = parse_catalog(body.to_string().as_bytes()).unwrap();
        assert_eq!(
            catalog
                .default_free(Some(&AccountStatus::default()))
                .as_deref(),
            Some("gpt-6-luna-free")
        );
        // No free models advertised → prefer a paid coding model.
        let body = json!({"data": [
            {"id": "glm-5.3-flash-uncensored", "capabilities": {"tools": true}},
            {"id": "deepseek-v4.1-flash-1214", "capabilities": {"tools": true}}
        ]});
        let catalog = parse_catalog(body.to_string().as_bytes()).unwrap();
        assert_eq!(
            catalog.default_model(None).as_deref(),
            Some("deepseek-v4.1-flash-1214")
        );
        // Missing preferred free but Entry Paid → deepseek free.
        let body = json!({"data": [{
            "id": "deepseek-v4.1-flash-1214-free",
            "capabilities": {"tools": true},
            "free_access": {"min_tier": "entry_paid"}
        }]});
        let catalog = parse_catalog(body.to_string().as_bytes()).unwrap();
        let account = AccountStatus {
            funded: true,
            ..Default::default()
        };
        assert_eq!(
            catalog.default_free(Some(&account)).as_deref(),
            Some("deepseek-v4.1-flash-1214-free")
        );
    }

    #[test]
    fn referral_url_keeps_query_and_fragment_and_is_idempotent() {
        assert_eq!(
            referral_url(&format!("{CONNECT_URL}?code=BCDF-GHJK")),
            format!("{CONNECT_URL}?code=BCDF-GHJK&ref=nativecode")
        );
        assert_eq!(
            referral_url(CONNECT_URL),
            format!("{CONNECT_URL}?ref=nativecode")
        );
        assert_eq!(
            referral_url("https://malibu.tech/console/keys/?ref=other&tab=usage"),
            "https://malibu.tech/console/keys/?tab=usage&ref=nativecode"
        );
        assert_eq!(
            referral_url("https://malibu.tech/console/connect?code=1#approve"),
            "https://malibu.tech/console/connect?code=1&ref=nativecode#approve"
        );
        let once = referral_url(CONNECT_URL);
        assert_eq!(referral_url(&once), once, "idempotent");
        assert_eq!(referral_url("   "), "");
        assert_eq!(console_url(), format!("{CONSOLE_URL}?ref=nativecode"));
    }

    #[test]
    fn device_open_url_falls_back_to_verification_uri_with_referral() {
        let auth = DeviceAuth {
            user_code: "BCDF-GHJK".into(),
            verification_uri: CONNECT_URL.into(),
            verification_uri_complete: String::new(),
            expires_in: 600,
            interval: 5,
        };
        assert_eq!(auth.open_url(), format!("{CONNECT_URL}?ref=nativecode"));
    }

    #[test]
    fn fetch_catalog_sends_bearer_and_reports_errors_without_key() {
        let mock = Mock::start(|_index, method, path, _body| {
            assert_eq!(method, "GET");
            assert_eq!(path, "/v1/models");
            (
                200,
                json!({"data": [{
                    "id": "gpt-6-luna-free",
                    "capabilities": {"tools": true, "context_length": 131072},
                    "free_access": {"min_tier": "test_drive", "requires": "verified_account"}
                }]})
                .to_string(),
            )
        });
        let catalog =
            fetch_catalog_at(&mock.base, Some("mp_header_secret"), Duration::from_secs(2)).unwrap();
        assert_eq!(catalog.free_models().len(), 1);
        let requests = mock.requests();
        assert_eq!(requests.len(), 1);
        assert!(requests[0]
            .head
            .to_ascii_lowercase()
            .contains("authorization: bearer mp_header_secret"));

        let mock = Mock::start(|_index, _method, _path, _body| {
            (
                401,
                json!({"error": {"message": "invalid api key"}}).to_string(),
            )
        });
        let error = fetch_catalog_at(&mock.base, Some("mp_header_secret"), Duration::from_secs(2))
            .unwrap_err();
        assert!(error.contains("rejected the API key"), "{error}");
        assert!(error.contains("Reconnect Malibu"), "{error}");
        assert!(!error.contains("mp_header_secret"), "{error}");

        let mock = Mock::start(|_index, _method, _path, _body| {
            (429, json!({"error": {"message": "slow down"}}).to_string())
        });
        let error = fetch_catalog_at(&mock.base, None, Duration::from_secs(2)).unwrap_err();
        assert!(error.contains("rate limiting"), "{error}");

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        drop(listener);
        let error = fetch_catalog_at(
            &format!("http://{addr}/v1"),
            Some("mp_header_secret"),
            Duration::from_secs(2),
        )
        .unwrap_err();
        assert!(error.starts_with("Offline: cannot reach Malibu"), "{error}");
        assert!(!error.contains("mp_header_secret"), "{error}");
    }

    #[test]
    fn pi_config_is_merged_idempotently_with_backups_and_no_plaintext_key() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(".pi/agent/models.json");
        let catalog = catalog_fixture();
        let first = write_pi_config(&path, &catalog).unwrap();
        assert!(first.changed);
        assert!(first.backup.is_none());
        assert!(!first.pre_existing_provider);
        let raw = std::fs::read_to_string(&path).unwrap();
        assert!(
            !raw.contains("mp_"),
            "no plaintext secret in provider config"
        );
        let value: Value = serde_json::from_str(&raw).unwrap();
        assert_eq!(
            value["$schema"],
            "https://pi.dev/schemas/models.schema.json"
        );
        let provider = &value["providers"]["malibu"];
        assert_eq!(provider["baseUrl"], BASE_URL);
        assert_eq!(provider["apiKey"], "$MALIBU_API_KEY");
        assert_eq!(provider["api"], "openai-completions");
        assert_eq!(provider["authHeader"], true);
        assert_eq!(provider["compat"]["maxTokensField"], "max_tokens");
        let models = provider["models"].as_array().unwrap();
        let ids: Vec<&str> = models
            .iter()
            .map(|model| model["id"].as_str().unwrap())
            .collect();
        assert_eq!(
            ids,
            vec![
                "gpt-6-luna-free",
                "deepseek-v4.1-flash-1214-free",
                "deepseek-v4.1-flash-1214-uncensored-free",
                "deepseek-v4.1-flash-1214",
                "glm-5.3-flash-uncensored"
            ]
        );
        let luna = &models[0];
        assert_eq!(luna["contextWindow"], 131_072);
        assert_eq!(luna["maxTokens"], 32_768);
        assert_eq!(luna["cost"]["input"], 0.0);
        assert_eq!(luna["input"], json!(["text"]));
        let deepseek = &models[1];
        assert_eq!(deepseek["input"], json!(["text", "image"]));

        let second = write_pi_config(&path, &catalog).unwrap();
        assert!(!second.changed);
        assert!(second.backup.is_none());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), raw);
    }

    #[test]
    fn pi_config_preserves_other_providers_and_backs_up_the_original() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("agent/models.json");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let original = serde_json::to_string_pretty(&json!({
            "providers": {
                "openai": {
                    "apiKey": "$OPENAI_API_KEY",
                    "models": [{"id": "gpt-5", "name": "GPT-5"}]
                },
                "malibu": {
                    "custom": "keep-me",
                    "apiKey": "$OLD_KEY",
                    "models": [
                        {"id": "my-custom-model", "name": "Mine"},
                        {"id": "retired-model-free", "name": "Old free"}
                    ]
                }
            },
            "customRoot": true
        }))
        .unwrap();
        std::fs::write(&path, &original).unwrap();
        let catalog = catalog_fixture();
        let write = write_pi_config(&path, &catalog).unwrap();
        assert!(write.changed);
        assert!(write.pre_existing_provider);
        let backup = write.backup.expect("backup path");
        assert_eq!(backup, path.with_file_name("models.json.native-code.bak"));
        assert_eq!(std::fs::read_to_string(&backup).unwrap(), original);
        let value: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(value["customRoot"], true);
        assert_eq!(value["providers"]["openai"]["models"][0]["id"], "gpt-5");
        assert_eq!(value["providers"]["malibu"]["custom"], "keep-me");
        assert_eq!(value["providers"]["malibu"]["apiKey"], "$MALIBU_API_KEY");
        let ids: Vec<&str> = value["providers"]["malibu"]["models"]
            .as_array()
            .unwrap()
            .iter()
            .map(|model| model["id"].as_str().unwrap())
            .collect();
        assert!(ids.contains(&"my-custom-model"));
        assert!(!ids.contains(&"retired-model-free"));
        assert!(ids.contains(&"gpt-6-luna-free"));
        // A second write is a no-op and never overwrites the original backup.
        let again = write_pi_config(&path, &catalog).unwrap();
        assert!(!again.changed);
        assert_eq!(std::fs::read_to_string(&backup).unwrap(), original);

        // Removing the managed provider keeps other providers and custom root keys.
        assert!(remove_pi_provider(&path).unwrap());
        let value: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert!(value["providers"].get("malibu").is_none());
        assert_eq!(value["providers"]["openai"]["models"][0]["id"], "gpt-5");
        assert_eq!(value["customRoot"], true);
        assert!(!remove_pi_provider(&path).unwrap());
    }

    #[test]
    fn pi_config_never_clobbers_invalid_json() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("models.json");
        std::fs::write(&path, "{not json").unwrap();
        let error = write_pi_config(&path, &catalog_fixture()).unwrap_err();
        assert!(error.contains("not valid JSON"), "{error}");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "{not json");
        assert!(!path.with_file_name("models.json.native-code.bak").exists());
        assert!(!remove_pi_provider(&path).unwrap());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "{not json");
        std::fs::write(&path, "[1,2,3]").unwrap();
        assert!(write_pi_config(&path, &catalog_fixture()).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "[1,2,3]");
    }

    #[test]
    fn connection_state_round_trips_without_secrets() {
        let dir = tempfile::tempdir().unwrap();
        let state = ConnectionState {
            vault_entry_id: Some("ent_fixture".into()),
            selected_model: Some("gpt-6-luna-free".into()),
            account_status: Some(AccountStatus {
                funded: true,
                plan_tier: "builder".into(),
                unlimited_active: false,
            }),
            catalog: Some(catalog_fixture()),
            pi_config_initialized: true,
            pi_provider_preexisting: false,
            ..Default::default()
        };
        save_state(dir.path(), &state).unwrap();
        let raw = std::fs::read_to_string(state_path(dir.path())).unwrap();
        assert!(!raw.contains("mp_"));
        let loaded = load_state(dir.path()).unwrap();
        assert_eq!(loaded.vault_entry_id.as_deref(), Some("ent_fixture"));
        assert_eq!(loaded.selected_model.as_deref(), Some("gpt-6-luna-free"));
        assert_eq!(loaded.account_status.unwrap().tier(), Tier::EntryPaid);
        assert_eq!(loaded.catalog.unwrap().free_models().len(), 3);
        assert!(loaded.pi_config_initialized);
        assert!(loaded.updated_ms > 0);
        std::fs::write(state_path(dir.path()), "{bad").unwrap();
        assert!(load_state(dir.path()).is_err());
    }

    #[test]
    fn vault_entry_helpers_handle_existing_entries_and_deletion() {
        let (_dir, vault) = test_vault();
        assert!(find_vault_entry(&vault).unwrap().is_none());
        assert!(read_api_key(&vault, None).unwrap().is_none());
        let view = store_api_key(&vault, "mp_fixture_vault_key", None).unwrap();
        assert_eq!(
            read_api_key(&vault, None).unwrap().unwrap().as_str(),
            "mp_fixture_vault_key"
        );
        assert_eq!(
            read_api_key(&vault, Some(&view.id))
                .unwrap()
                .unwrap()
                .as_str(),
            "mp_fixture_vault_key"
        );
        assert!(delete_api_key(&vault, Some(&view.id)).unwrap());
        assert!(find_vault_entry(&vault).unwrap().is_none());
        assert!(!delete_api_key(&vault, None).unwrap());
        assert!(store_api_key(&vault, "   ", None).is_err());
    }

    #[test]
    fn harness_env_injection_only_sets_the_variable_when_a_key_exists() {
        let mut command = Command::new("unused");
        inject_env(&mut command, Some("mp_fixture_env_key"));
        let env: Vec<(String, Option<String>)> = command
            .get_envs()
            .map(|(name, value)| {
                (
                    name.to_string_lossy().into_owned(),
                    value.map(|value| value.to_string_lossy().into_owned()),
                )
            })
            .collect();
        assert!(env.contains(&(ENV_VAR.to_string(), Some("mp_fixture_env_key".to_string()))));
        let args: Vec<_> = command.get_args().collect();
        assert!(args.is_empty(), "the key is never passed in argv");
        let mut empty = Command::new("unused");
        inject_env(&mut empty, None);
        assert_eq!(empty.get_envs().count(), 0);
        let mut blank = Command::new("unused");
        inject_env(&mut blank, Some("  "));
        assert_eq!(blank.get_envs().count(), 0);
    }
}
