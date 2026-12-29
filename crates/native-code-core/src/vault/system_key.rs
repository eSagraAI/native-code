//! The desktop's own credential store, for the key that wraps a vault's
//! master key: the Secret Service (GNOME Keyring, KWallet) on Linux and the
//! login keychain on macOS. Windows uses DPAPI instead.
//!
//! The store keeps a random 256-bit key per vault and the vault file keeps the
//! master key sealed with it, so neither half opens the vault alone.
use super::crypto::KEY_BYTES;
use base64::{engine::general_purpose::STANDARD, Engine};
use std::{sync::mpsc, time::Duration};
use zeroize::Zeroizing;

#[cfg(not(test))]
const SERVICE: &str = "ai.esagra.nativecode.vault";

/// How long the app waits for the store while it starts. A locked keyring asks
/// for its password in a dialog of its own, which may take the user minutes.
pub const STARTUP_WAIT: Duration = Duration::from_secs(4);

pub const WAITING: &str = "The system keyring has not answered yet. If it is asking for its password, enter it and open Settings -> Vault again.";

pub fn save(account: &str, key: &[u8; KEY_BYTES]) -> Result<(), String> {
    let encoded = Zeroizing::new(STANDARD.encode(key));
    store::save(account, &encoded).map_err(|error| {
        let help = if cfg!(target_os = "macos") {
            "Unlock the login keychain in Keychain Access"
        } else {
            "Install GNOME Keyring or KWallet"
        };
        format!("No system keyring is available to protect the vault ({error}). {help}, or protect the vault with a master passphrase.")
    })
}

pub fn load(account: &str) -> Result<Zeroizing<[u8; KEY_BYTES]>, String> {
    let encoded = store::load(account)?.ok_or(
        "The system keyring has no key for this vault. It may belong to another user or computer; restore a backup or import an encrypted export.",
    )?;
    let bytes = Zeroizing::new(
        STANDARD
            .decode(encoded.as_bytes())
            .map_err(|_| "The system keyring returned a damaged vault key.")?,
    );
    let key: [u8; KEY_BYTES] = bytes
        .as_slice()
        .try_into()
        .map_err(|_| "The system keyring returned a damaged vault key.")?;
    Ok(Zeroizing::new(key))
}

/// Runs `work` on its own thread and waits at most `limit`. The work goes on
/// after a timeout, so a slow answer still takes effect.
pub fn within<T: Send + 'static>(
    limit: Duration,
    work: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    let (sender, receiver) = mpsc::channel();
    #[cfg(test)]
    let absent = store::ABSENT.with(std::cell::Cell::get);
    std::thread::Builder::new()
        .name("vault-keyring".into())
        .spawn(move || {
            #[cfg(test)]
            store::ABSENT.with(|slot| slot.set(absent));
            let _ = sender.send(work());
        })
        .map_err(|error| error.to_string())?;
    receiver
        .recv_timeout(limit)
        .unwrap_or_else(|_| Err(WAITING.into()))
}

#[cfg(not(test))]
mod store {
    use super::SERVICE;
    use zeroize::Zeroizing;

    fn entry(account: &str) -> Result<keyring::Entry, String> {
        keyring::Entry::new(SERVICE, account).map_err(|error| error.to_string())
    }

    pub fn save(account: &str, value: &str) -> Result<(), String> {
        entry(account)?
            .set_password(value)
            .map_err(|error| error.to_string())
    }

    pub fn load(account: &str) -> Result<Option<Zeroizing<String>>, String> {
        match entry(account)?.get_password() {
            Ok(value) => Ok(Some(Zeroizing::new(value))),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(error) => Err(format!(
                "The system keyring could not be opened ({error}). Unlock it and try again."
            )),
        }
    }
}

/// Tests never touch the user's keyring.
#[cfg(test)]
pub mod store {
    use std::{
        cell::Cell,
        collections::HashMap,
        sync::{LazyLock, Mutex},
    };
    use zeroize::Zeroizing;

    static KEYS: LazyLock<Mutex<HashMap<String, String>>> = LazyLock::new(Default::default);

    thread_local! {
        /// Set to act as a desktop without a Secret Service.
        pub static ABSENT: Cell<bool> = const { Cell::new(false) };
    }

    pub fn save(account: &str, value: &str) -> Result<(), String> {
        if ABSENT.with(Cell::get) {
            return Err("no secret service".into());
        }
        KEYS.lock().unwrap().insert(account.into(), value.into());
        Ok(())
    }

    pub fn load(account: &str) -> Result<Option<Zeroizing<String>>, String> {
        if ABSENT.with(Cell::get) {
            return Err("The system keyring could not be opened (no secret service).".into());
        }
        Ok(KEYS
            .lock()
            .unwrap()
            .get(account)
            .cloned()
            .map(Zeroizing::new))
    }

    pub fn forget(account: &str) {
        KEYS.lock().unwrap().remove(account);
    }
}
