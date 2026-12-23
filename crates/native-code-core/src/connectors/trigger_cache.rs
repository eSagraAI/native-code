//! Disk cache for Composio trigger types per toolkit (metadata only, never
//! credentials). Stored in `<data dir>/connectors/trigger-cache.json` with a
//! 24 h TTL per toolkit; callers fall back to stale entries or report errors.
use super::types::{TriggerTypeView, CATALOG_TTL_MS};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;

pub const TRIGGER_CACHE_FILE: &str = "trigger-cache.json";
const CACHE_VERSION: u32 = 1;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CachedToolkitTriggers {
    #[serde(default)]
    pub fetched_at_ms: u64,
    #[serde(default)]
    pub triggers: Vec<TriggerTypeView>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TriggerCache {
    #[serde(default)]
    pub version: u32,
    #[serde(default)]
    pub toolkits: BTreeMap<String, CachedToolkitTriggers>,
}

impl Default for TriggerCache {
    fn default() -> Self {
        Self {
            version: CACHE_VERSION,
            toolkits: BTreeMap::new(),
        }
    }
}

impl TriggerCache {
    pub fn load(root: &Path) -> Result<Self, String> {
        let path = root.join(TRIGGER_CACHE_FILE);
        match std::fs::read_to_string(&path) {
            Ok(text) => {
                let cache: Self = serde_json::from_str(&text)
                    .map_err(|error| format!("Invalid {}: {error}", path.display()))?;
                if cache.version != CACHE_VERSION {
                    return Err(format!(
                        "Unsupported trigger cache version in {}.",
                        path.display()
                    ));
                }
                Ok(cache)
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(error) => Err(format!("Cannot read {}: {error}", path.display())),
        }
    }

    pub fn save(&self, root: &Path) -> Result<(), String> {
        let path = root.join(TRIGGER_CACHE_FILE);
        let encoded = serde_json::to_vec_pretty(self).map_err(|error| error.to_string())?;
        let temporary = root.join(format!(
            ".{TRIGGER_CACHE_FILE}.{}.tmp",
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

    pub fn entry(&self, toolkit: &str) -> Option<&CachedToolkitTriggers> {
        self.toolkits.get(toolkit)
    }

    pub fn put(&mut self, toolkit: &str, fetched_at_ms: u64, triggers: Vec<TriggerTypeView>) {
        self.version = CACHE_VERSION;
        self.toolkits.insert(
            toolkit.to_owned(),
            CachedToolkitTriggers {
                fetched_at_ms,
                triggers,
            },
        );
    }
}

impl CachedToolkitTriggers {
    pub fn is_stale(&self, now_ms: u64) -> bool {
        now_ms.saturating_sub(self.fetched_at_ms) >= CATALOG_TTL_MS
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::connectors::types::TriggerConfigField;

    fn sample_trigger() -> TriggerTypeView {
        TriggerTypeView {
            slug: "GITHUB_COMMIT_EVENT".into(),
            name: "Commit event".into(),
            description: "New commit".into(),
            toolkit: "github".into(),
            types: vec!["webhook".into()],
            requires_webhook_endpoint_setup: false,
            config_fields: vec![TriggerConfigField {
                name: "owner".into(),
                kind: "string".into(),
                required: true,
                description: "Repository owner".into(),
            }],
        }
    }

    #[test]
    fn roundtrips_and_respects_ttl_per_toolkit() {
        let dir = tempfile::tempdir().unwrap();
        let now = 10_000_000u64;
        let mut cache = TriggerCache::default();
        cache.put("github", now - 1_000, vec![sample_trigger()]);
        cache.save(dir.path()).unwrap();
        let loaded = TriggerCache::load(dir.path()).unwrap();
        let entry = loaded.entry("github").unwrap();
        assert_eq!(entry.triggers.len(), 1);
        assert_eq!(entry.triggers[0].required_fields(), vec!["owner"]);
        assert!(!entry.is_stale(now));
        assert!(entry.is_stale(now - 1_000 + CATALOG_TTL_MS));
        assert!(loaded.entry("slack").is_none());
        assert!(TriggerCache::load(&dir.path().join("missing")).is_ok());
        std::fs::write(dir.path().join(TRIGGER_CACHE_FILE), "{bad").unwrap();
        assert!(TriggerCache::load(dir.path()).is_err());
    }
}
