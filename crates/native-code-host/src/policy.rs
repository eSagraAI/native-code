//! What this machine's owner allows Bots to do here. Everything starts off.
use crate::store::Store;
use serde::{Deserialize, Serialize};

const KEY: &str = "policy";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Policy {
    /// Bots may live and work here.
    pub bots: bool,
    /// Agents may see and control this machine's desktop.
    pub computer: bool,
}

impl Policy {
    pub fn load(store: &Store) -> Result<Self, String> {
        Ok(store
            .setting(KEY)?
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default())
    }

    pub fn save(self, store: &Store, by: &str) -> Result<(), String> {
        store.save_setting(KEY, &serde_json::to_string(&self).unwrap())?;
        store.audit(
            "policy",
            &serde_json::json!({"by":by,"bots":self.bots,"computer":self.computer}),
        )?;
        self.apply();
        Ok(())
    }

    pub fn apply(self) {
        native_code_core::computer::configure_global(native_code_core::computer::ComputerConfig {
            enabled: self.computer,
            ..Default::default()
        });
    }
}
