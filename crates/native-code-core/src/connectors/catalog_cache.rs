//! Disk cache for the remote Composio toolkit catalog. Only normalized,
//! non-secret metadata is stored (`catalog-cache.json` under the connectors
//! data directory). The cache is bounded by a TTL; callers fall back to the
//! last cache or the curated catalog when the network is unavailable.
use super::catalog::RemoteApp;
use super::types::{CATALOG_CACHE_FILE, CATALOG_TTL_MS};
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

const CACHE_VERSION: u32 = 1;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogCache {
    #[serde(default)]
    pub version: u32,
    #[serde(default)]
    pub fetched_at_ms: u64,
    #[serde(default)]
    pub apps: Vec<RemoteApp>,
}

impl CatalogCache {
    pub fn new(fetched_at_ms: u64, apps: Vec<RemoteApp>) -> Self {
        Self {
            version: CACHE_VERSION,
            fetched_at_ms,
            apps,
        }
    }

    pub fn is_stale(&self, now_ms: u64) -> bool {
        now_ms.saturating_sub(self.fetched_at_ms) >= CATALOG_TTL_MS
    }

    /// Loads a valid cache; a missing file is `Ok(None)`, while corrupt or
    /// unsupported files return an actionable error so the UI can report it
    /// without blocking the curated catalog.
    pub fn load(root: &Path) -> Result<Option<Self>, String> {
        let path = root.join(CATALOG_CACHE_FILE);
        match std::fs::read_to_string(&path) {
            Ok(text) => {
                let cache: Self = serde_json::from_str(&text)
                    .map_err(|error| format!("Invalid {}: {error}", path.display()))?;
                if cache.version != CACHE_VERSION {
                    return Err(format!(
                        "Unsupported connector catalog cache version in {}.",
                        path.display()
                    ));
                }
                Ok(Some(cache))
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(format!("Cannot read {}: {error}", path.display())),
        }
    }

    pub fn save(&self, root: &Path) -> Result<(), String> {
        let path = root.join(CATALOG_CACHE_FILE);
        let encoded = serde_json::to_vec_pretty(self).map_err(|error| error.to_string())?;
        let temporary = root.join(format!(
            ".{CATALOG_CACHE_FILE}.{}.tmp",
            rand::random::<u128>()
        ));
        let result = (|| -> std::io::Result<()> {
            use std::io::Write;
            let mut options = std::fs::OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(0o600);
            }
            let mut file = options.open(&temporary)?;
            file.write_all(&encoded)?;
            file.sync_all()?;
            std::fs::rename(&temporary, &path)
        })();
        if result.is_err() {
            let _ = std::fs::remove_file(&temporary);
        }
        result.map_err(|error| format!("Cannot save {}: {error}", path.display()))
    }
}

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis().min(u128::from(u64::MAX)) as u64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::connectors::catalog::normalize_remote_toolkit;

    fn sample_app(slug: &str, name: &str) -> RemoteApp {
        normalize_remote_toolkit(
            slug,
            name,
            "description",
            &["developer-tools".into()],
            Some("https://logos.composio.dev/api/x"),
            1,
        )
        .unwrap()
    }

    #[test]
    fn cache_roundtrips_and_respects_ttl() {
        let dir = tempfile::tempdir().unwrap();
        let now = 10_000_000u64;
        let cache = CatalogCache::new(now - 1_000, vec![sample_app("twilio", "Twilio")]);
        cache.save(dir.path()).unwrap();
        let loaded = CatalogCache::load(dir.path()).unwrap().unwrap();
        assert_eq!(loaded.apps.len(), 1);
        assert_eq!(loaded.apps[0].slug, "twilio");
        assert!(!loaded.is_stale(now));
        assert!(loaded.is_stale(now - 1_000 + CATALOG_TTL_MS));
        // Missing cache is not an error; corrupt/old-version caches are.
        assert!(CatalogCache::load(&dir.path().join("missing"))
            .unwrap()
            .is_none());
        std::fs::write(dir.path().join(CATALOG_CACHE_FILE), "{not json").unwrap();
        assert!(CatalogCache::load(dir.path()).is_err());
        let mut wrong = cache;
        wrong.version = 99;
        std::fs::write(
            dir.path().join(CATALOG_CACHE_FILE),
            serde_json::to_vec(&wrong).unwrap(),
        )
        .unwrap();
        assert!(CatalogCache::load(dir.path()).is_err());
    }
}
