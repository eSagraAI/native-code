//! Process-wide web service: settings, Vault key resolution at call time,
//! provider dispatch and the Settings "Test" probes.
use super::config::{self, Config, FetchProvider, SearchProvider};
use super::http::{HttpClient, NetworkPolicy};
use super::providers::{self, Endpoints, Fetched, SearchRequest, SearchResponse};
use crate::vault::redact_secret;
use std::{
    collections::VecDeque,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock},
    time::{Duration, Instant},
};
use zeroize::Zeroizing;

type KeyResolver = Arc<dyn Fn(&str) -> Result<Zeroizing<String>, String> + Send + Sync>;

static GLOBAL: OnceLock<Arc<WebService>> = OnceLock::new();

/// Identical `web_search` calls (same provider, query and paging/freshness)
/// reuse the same response for a short window instead of contacting the
/// provider again. Errors are never cached.
const SEARCH_CACHE_TTL: Duration = Duration::from_secs(5 * 60);
const SEARCH_CACHE_LIMIT: usize = 64;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct SearchCacheKey {
    provider: SearchProvider,
    query: String,
    limit: usize,
    offset: usize,
    freshness: Option<super::providers::Freshness>,
}

struct SearchCacheEntry {
    key: SearchCacheKey,
    response: SearchResponse,
    stored_at: Instant,
}

#[derive(Default)]
struct SearchCache {
    entries: VecDeque<SearchCacheEntry>,
}

impl SearchCache {
    fn get(&mut self, key: &SearchCacheKey, now: Instant) -> Option<SearchResponse> {
        self.purge(now);
        let position = self.entries.iter().position(|entry| &entry.key == key)?;
        let entry = self.entries.remove(position)?;
        let response = entry.response.clone();
        self.entries.push_back(entry);
        Some(response)
    }

    fn insert(&mut self, key: SearchCacheKey, response: SearchResponse, now: Instant) {
        self.purge(now);
        self.entries.retain(|entry| entry.key != key);
        while self.entries.len() >= SEARCH_CACHE_LIMIT {
            self.entries.pop_front();
        }
        self.entries.push_back(SearchCacheEntry {
            key,
            response,
            stored_at: now,
        });
    }

    fn purge(&mut self, now: Instant) {
        self.entries
            .retain(|entry| now.saturating_duration_since(entry.stored_at) < SEARCH_CACHE_TTL);
    }

    fn clear(&mut self) {
        self.entries.clear();
    }
}

fn normalize_query(query: &str) -> String {
    query.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Installs the process-wide web service rooted at the app's data directory.
/// The first root wins, like the other desktop services.
pub fn init_global(root: PathBuf) -> Result<Arc<WebService>, String> {
    if let Some(existing) = GLOBAL.get() {
        return Ok(existing.clone());
    }
    let service = Arc::new(WebService::start(root)?);
    let _ = GLOBAL.set(service.clone());
    Ok(service)
}

pub fn global() -> Option<Arc<WebService>> {
    GLOBAL.get().cloned()
}

/// Whether web tools are ready for turns. The defaults need no key, so this
/// is true from the first boot while the settings file is valid.
pub fn available() -> bool {
    global().is_some_and(|service| service.available())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TestReport {
    pub ok: bool,
    pub message: String,
}

pub struct WebService {
    root: PathBuf,
    resolve_key: KeyResolver,
    http: HttpClient,
    endpoints: Endpoints,
    search_cache: Mutex<SearchCache>,
}

impl WebService {
    /// Starts the service under the app's data directory with Vault-backed
    /// key resolution, fixed official endpoints and strict SSRF policy.
    pub fn start(root: PathBuf) -> Result<Self, String> {
        Self::with_options(
            root,
            Arc::new(resolve_vault_key),
            Endpoints::default(),
            NetworkPolicy::Public,
        )
    }

    pub(crate) fn with_options(
        root: PathBuf,
        resolve_key: KeyResolver,
        endpoints: Endpoints,
        policy: NetworkPolicy,
    ) -> Result<Self, String> {
        Ok(Self {
            root,
            resolve_key,
            http: HttpClient::new(policy),
            endpoints,
            search_cache: Mutex::new(SearchCache::default()),
        })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn config(&self) -> Result<Config, String> {
        config::load_at(&self.root)
    }

    pub fn save_config(&self, config: &Config) -> Result<(), String> {
        config::save_at(&self.root, config)?;
        self.search_cache
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .clear();
        Ok(())
    }

    pub fn available(&self) -> bool {
        self.config().is_ok_and(|config| config.available())
    }

    pub(crate) fn resolve_api_key(&self, reference: &str) -> Result<Zeroizing<String>, String> {
        (self.resolve_key)(reference.trim())
    }

    fn key_for(
        &self,
        reference: &str,
        provider_label: &str,
    ) -> Result<Option<Zeroizing<String>>, String> {
        let reference = reference.trim();
        if reference.is_empty() {
            return Ok(None);
        }
        self.resolve_api_key(reference)
            .map(Some)
            .map_err(|error| {
                format!(
                    "{provider_label} API key is unavailable: {}. Fix it in Settings -> Web / Vault or select a free provider.",
                    error.trim_end_matches('.')
                )
            })
    }

    pub fn search(
        &self,
        request: &SearchRequest,
        override_provider: Option<SearchProvider>,
    ) -> Result<SearchResponse, String> {
        let config = self
            .config()
            .map_err(|error| format!("Web settings error: {error}"))?;
        let provider = override_provider.unwrap_or(config.search_provider);
        let cache_key = SearchCacheKey {
            provider,
            query: normalize_query(&request.query),
            limit: request.limit,
            offset: request.offset,
            freshness: request.freshness,
        };
        if let Some(response) = self
            .search_cache
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .get(&cache_key, Instant::now())
        {
            return Ok(response);
        }
        let reference = config.search_reference(provider);
        let key = self.key_for(reference, provider.label())?;
        let secret = key.as_deref().map(String::as_str);
        let response = providers::search(provider, &self.http, &self.endpoints, request, secret)
            .map_err(|error| redact_secret(&error, secret.unwrap_or("")))?;
        self.search_cache
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .insert(cache_key, response.clone(), Instant::now());
        Ok(response)
    }

    pub fn fetch(
        &self,
        url: &str,
        override_provider: Option<FetchProvider>,
    ) -> Result<Fetched, String> {
        let config = self
            .config()
            .map_err(|error| format!("Web settings error: {error}"))?;
        let provider = override_provider.unwrap_or(config.fetch_provider);
        let reference = config.fetch_reference(provider);
        let key = self.key_for(reference, provider.label())?;
        let secret = key.as_deref().map(String::as_str);
        providers::fetch(provider, &self.http, &self.endpoints, url, secret)
            .map_err(|error| redact_secret(&error, secret.unwrap_or("")))
    }

    /// One small real search against the selected provider for Settings ->
    /// Web -> Test. Uses the saved key references; no key is ever logged.
    pub fn test_search(&self, provider: SearchProvider) -> TestReport {
        let started = Instant::now();
        let request = SearchRequest {
            query: "Native Code".to_string(),
            limit: 1,
            offset: 0,
            freshness: None,
        };
        match self.search(&request, Some(provider)) {
            Ok(response) => TestReport {
                ok: true,
                message: format!(
                    "{} responded in {} ms ({} result{}).",
                    provider.label(),
                    started.elapsed().as_millis(),
                    response.count,
                    if response.count == 1 { "" } else { "s" }
                ),
            },
            Err(error) => TestReport {
                ok: false,
                message: error,
            },
        }
    }

    /// One small real fetch of `https://example.org/` for Settings -> Web ->
    /// Test.
    pub fn test_fetch(&self, provider: FetchProvider) -> TestReport {
        let started = Instant::now();
        match self.fetch("https://example.org/", Some(provider)) {
            Ok(fetched) => TestReport {
                ok: true,
                message: format!(
                    "{} read {} in {} ms ({} characters, title: {}).",
                    provider.label(),
                    fetched.final_url,
                    started.elapsed().as_millis(),
                    fetched.markdown.chars().count(),
                    if fetched.title.is_empty() {
                        "none"
                    } else {
                        fetched.title.as_str()
                    }
                ),
            },
            Err(error) => TestReport {
                ok: false,
                message: error,
            },
        }
    }
}

#[cfg(test)]
mod cache_tests {
    use super::{SearchCache, SearchCacheKey, SEARCH_CACHE_LIMIT, SEARCH_CACHE_TTL};
    use crate::web::config::SearchProvider;
    use crate::web::providers::SearchResponse;
    use std::time::{Duration, Instant};

    fn key(query: &str) -> SearchCacheKey {
        SearchCacheKey {
            provider: SearchProvider::DuckDuckGo,
            query: query.into(),
            limit: 8,
            offset: 0,
            freshness: None,
        }
    }

    fn response(query: &str) -> SearchResponse {
        SearchResponse {
            provider: "duckduckgo".into(),
            query: query.into(),
            count: 0,
            results: Vec::new(),
            next_offset: None,
        }
    }

    #[test]
    fn cache_hits_expire_and_refresh_lru_order() {
        let mut cache = SearchCache::default();
        let now = Instant::now();
        cache.insert(key("rust"), response("rust"), now);
        assert!(cache
            .get(&key("rust"), now + Duration::from_secs(1))
            .is_some());
        assert!(cache
            .get(&key("other"), now + Duration::from_secs(1))
            .is_none());
        assert!(cache.get(&key("rust"), now + SEARCH_CACHE_TTL).is_none());
        cache.insert(key("a"), response("a"), now);
        cache.insert(key("b"), response("b"), now);
        assert!(cache.get(&key("a"), now + Duration::from_secs(1)).is_some());
        assert!(cache.get(&key("b"), now + Duration::from_secs(1)).is_some());
        cache.clear();
        assert!(cache.get(&key("a"), now + Duration::from_secs(1)).is_none());
    }

    #[test]
    fn cache_is_bounded_and_replaces_same_key() {
        let mut cache = SearchCache::default();
        let now = Instant::now();
        for index in 0..SEARCH_CACHE_LIMIT + 5 {
            cache.insert(key(&format!("q{index}")), response("x"), now);
        }
        assert_eq!(cache.entries.len(), SEARCH_CACHE_LIMIT);
        assert!(cache
            .get(&key("q0"), now + Duration::from_secs(1))
            .is_none());
        cache.insert(key("q4"), response("fresh"), now + Duration::from_secs(1));
        assert_eq!(cache.entries.len(), SEARCH_CACHE_LIMIT);
        assert_eq!(
            cache
                .get(&key("q4"), now + Duration::from_secs(2))
                .unwrap()
                .query,
            "fresh"
        );
    }
}

pub fn resolve_vault_key(reference: &str) -> Result<Zeroizing<String>, String> {
    let entry = crate::engines::vault_reference(reference)?;
    let service = crate::vault::global().ok_or_else(|| {
        "The Vault is not initialized. Unlock it in Settings -> Vault before using web providers that need an API key."
            .to_string()
    })?;
    let secret = match service.peek(entry) {
        Ok(secret) => secret,
        Err(_) => {
            let found = service.list(Some(entry), None, None)?;
            let matches: Vec<_> = found.into_iter().filter(|row| row.name == entry).collect();
            match matches.as_slice() {
                [one] => service.peek(&one.id)?,
                [] => {
                    return Err(format!(
                        "Vault entry not found: {entry}. Add the API key in Settings -> Vault and reference it as vault:{entry} in Settings -> Web."
                    ));
                }
                _ => {
                    return Err(format!(
                        "More than one Vault entry is named {entry}; reference its id instead (vault:<id>)."
                    ));
                }
            }
        }
    };
    let trimmed = secret.trim();
    if trimmed.is_empty() {
        return Err(format!(
            "Vault entry {entry} is empty. Store the provider API key in Settings -> Vault."
        ));
    }
    Ok(Zeroizing::new(trimmed.to_owned()))
}
