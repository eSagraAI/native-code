//! Authenticated encryption for the vault at rest.
//!
//! Every secret is sealed with AES-256-GCM under a random 96-bit nonce that is
//! generated fresh for each write, so two writes of the same plaintext never
//! share a nonce. The 256-bit master key is itself wrapped before it touches
//! disk: with Windows DPAPI (`CryptProtectData`, user scope, no UI), with a key
//! kept in the desktop's keyring (Linux, macOS) or with a key derived from the
//! user's master passphrase (PBKDF2-HMAC-SHA256). Key material and plaintext
//! buffers are zeroized on drop.
use super::system_key;
use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::{Aes256Gcm, Nonce};
use sha2::Sha256;
use zeroize::{Zeroize, Zeroizing};

pub const KEY_BYTES: usize = 32;
pub const NONCE_BYTES: usize = 12;
/// PBKDF2-HMAC-SHA256 rounds for the master passphrase (OWASP 2023 guidance).
pub const KDF_ROUNDS: u32 = 600_000;
pub const SALT_BYTES: usize = 16;

/// A 256-bit master key that zeroizes itself when dropped.
pub struct MasterKey(Zeroizing<[u8; KEY_BYTES]>);

impl MasterKey {
    pub fn generate() -> Self {
        Self(Zeroizing::new(rand::random::<[u8; KEY_BYTES]>()))
    }

    pub fn from_bytes(bytes: [u8; KEY_BYTES]) -> Self {
        Self(Zeroizing::new(bytes))
    }

    pub fn expose(&self) -> &[u8; KEY_BYTES] {
        &self.0
    }
}

pub fn random_nonce() -> [u8; NONCE_BYTES] {
    rand::random::<[u8; NONCE_BYTES]>()
}

pub fn random_salt() -> [u8; SALT_BYTES] {
    rand::random::<[u8; SALT_BYTES]>()
}

/// AES-256-GCM seal. The tag is appended to the ciphertext by the crate; any
/// change to ciphertext, nonce or AAD makes [`open`] fail.
pub fn seal(
    key: &[u8; KEY_BYTES],
    nonce: &[u8; NONCE_BYTES],
    plaintext: &[u8],
    aad: &[u8],
) -> Result<Zeroizing<Vec<u8>>, String> {
    let cipher = Aes256Gcm::new_from_slice(key).map_err(|_| "Invalid vault key length")?;
    let nonce = Nonce::try_from(nonce.as_slice()).map_err(|_| "Invalid nonce length")?;
    let sealed = cipher
        .encrypt(
            &nonce,
            Payload {
                msg: plaintext,
                aad,
            },
        )
        .map_err(|_| "Encryption failed")?;
    Ok(Zeroizing::new(sealed))
}

/// AES-256-GCM open. A failure means the data was modified, corrupted, or
/// opened with the wrong key: callers map it to an actionable integrity error.
pub fn open(
    key: &[u8; KEY_BYTES],
    nonce: &[u8; NONCE_BYTES],
    ciphertext: &[u8],
    aad: &[u8],
) -> Result<Zeroizing<Vec<u8>>, String> {
    let cipher = Aes256Gcm::new_from_slice(key).map_err(|_| "Invalid vault key length")?;
    let nonce = Nonce::try_from(nonce.as_slice()).map_err(|_| "Invalid nonce length")?;
    let opened = cipher
        .decrypt(
            &nonce,
            Payload {
                msg: ciphertext,
                aad,
            },
        )
        .map_err(|_| "Integrity check failed")?;
    Ok(Zeroizing::new(opened))
}

/// Derives a 256-bit key-encryption key from a master passphrase.
pub fn derive_kek(passphrase: &str, salt: &[u8; SALT_BYTES], rounds: u32) -> MasterKey {
    let mut out = [0u8; KEY_BYTES];
    pbkdf2::pbkdf2_hmac::<Sha256>(passphrase.as_bytes(), salt, rounds, &mut out[..]);
    MasterKey::from_bytes(out)
}

/// Wraps the master key with a passphrase-derived KEK (AES-256-GCM, fresh
/// nonce). `aad` binds the wrap to the vault header.
pub fn wrap_with_passphrase(
    master: &MasterKey,
    passphrase: &str,
    salt: &[u8; SALT_BYTES],
    rounds: u32,
    aad: &[u8],
) -> Result<WrappedKey, String> {
    if passphrase.len() < 8 {
        return Err("The master passphrase must be at least 8 characters.".into());
    }
    let kek = derive_kek(passphrase, salt, rounds);
    let nonce = random_nonce();
    let data = seal(kek.expose(), &nonce, master.expose(), aad)?;
    Ok(WrappedKey {
        nonce: nonce.to_vec(),
        data: data.to_vec(),
    })
}

/// Unwraps the master key with a passphrase-derived KEK. A wrong passphrase
/// fails the GCM tag check and maps to [`UnlockError`]-style message by the
/// caller.
pub fn unwrap_with_passphrase(
    wrapped: &WrappedKey,
    passphrase: &str,
    salt: &[u8; SALT_BYTES],
    rounds: u32,
    aad: &[u8],
) -> Result<MasterKey, String> {
    if wrapped.nonce.len() != NONCE_BYTES {
        return Err("Integrity check failed".into());
    }
    let kek = derive_kek(passphrase, salt, rounds);
    let nonce: &[u8; NONCE_BYTES] = wrapped
        .nonce
        .as_slice()
        .try_into()
        .map_err(|_| "Integrity check failed")?;
    let plain = open(kek.expose(), nonce, &wrapped.data, aad)?;
    let bytes: [u8; KEY_BYTES] = plain
        .as_slice()
        .try_into()
        .map_err(|_| "Integrity check failed")?;
    Ok(MasterKey::from_bytes(bytes))
}

/// A wrapped (encrypted) master key as stored in the vault header.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WrappedKey {
    /// Empty for DPAPI blobs (DPAPI manages its own nonce); the GCM nonce for
    /// keyring and passphrase wraps.
    pub nonce: Vec<u8>,
    pub data: Vec<u8>,
}

/// The keyring entry of a wrap. The nonce is random and unique per wrap, so it
/// names the entry without adding a field to the vault header.
fn keyring_account(nonce: &[u8]) -> String {
    let id: String = nonce.iter().map(|byte| format!("{byte:02x}")).collect();
    format!("vault-{id}")
}

/// Wraps the master key with a fresh key kept in the desktop's keyring. `aad`
/// binds the wrap to the vault header.
pub fn wrap_with_keyring(master: &MasterKey, aad: &[u8]) -> Result<WrappedKey, String> {
    let kek = MasterKey::generate();
    let nonce = random_nonce();
    let data = seal(kek.expose(), &nonce, master.expose(), aad)?;
    system_key::save(&keyring_account(&nonce), kek.expose())?;
    Ok(WrappedKey {
        nonce: nonce.to_vec(),
        data: data.to_vec(),
    })
}

/// Unwraps the master key with the key the desktop's keyring holds for it.
pub fn unwrap_with_keyring(wrapped: &WrappedKey, aad: &[u8]) -> Result<MasterKey, String> {
    const DAMAGED: &str =
        "The vault key does not match the one in the system keyring; the file may have been modified.";
    let nonce: &[u8; NONCE_BYTES] = wrapped.nonce.as_slice().try_into().map_err(|_| DAMAGED)?;
    let kek = system_key::load(&keyring_account(nonce))?;
    let plain = open(&kek, nonce, &wrapped.data, aad).map_err(|_| DAMAGED)?;
    let bytes: [u8; KEY_BYTES] = plain.as_slice().try_into().map_err(|_| DAMAGED)?;
    Ok(MasterKey::from_bytes(bytes))
}

/// Zeroizes a byte buffer in place; used for plaintext scratch space.
pub fn wipe(buffer: &mut [u8]) {
    buffer.zeroize();
}

/// Windows DPAPI: protects data for the current user account. The blob can
/// only be unwrapped by the same user on the same machine.
#[cfg(windows)]
pub mod dpapi {
    use windows_sys::Win32::Foundation::{GetLastError, LocalFree, HLOCAL};
    use windows_sys::Win32::Security::Cryptography::{
        CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
    };

    fn last_error(context: &str) -> String {
        let code = unsafe { GetLastError() };
        format!("{context} failed (Windows error {code}).")
    }

    /// CryptProtectData with UI forbidden, current-user scope.
    pub fn protect(data: &[u8]) -> Result<Vec<u8>, String> {
        if data.is_empty() {
            return Err("Cannot protect an empty buffer.".into());
        }
        unsafe {
            let input = CRYPT_INTEGER_BLOB {
                cbData: data.len() as u32,
                pbData: data.as_ptr() as *mut u8,
            };
            let mut output = CRYPT_INTEGER_BLOB {
                cbData: 0,
                pbData: std::ptr::null_mut(),
            };
            let ok = CryptProtectData(
                &input,
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            );
            if ok == 0 {
                return Err(last_error("CryptProtectData"));
            }
            let blob = std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec();
            LocalFree(output.pbData as HLOCAL);
            Ok(blob)
        }
    }

    /// CryptUnprotectData. Fails when another user or machine tries to open
    /// the blob, which the caller reports as an actionable error.
    pub fn unprotect(data: &[u8]) -> Result<Vec<u8>, String> {
        if data.is_empty() {
            return Err("Cannot unprotect an empty buffer.".into());
        }
        unsafe {
            let input = CRYPT_INTEGER_BLOB {
                cbData: data.len() as u32,
                pbData: data.as_ptr() as *mut u8,
            };
            let mut output = CRYPT_INTEGER_BLOB {
                cbData: 0,
                pbData: std::ptr::null_mut(),
            };
            let ok = CryptUnprotectData(
                &input,
                std::ptr::null_mut(),
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            );
            if ok == 0 {
                return Err(last_error("CryptUnprotectData"));
            }
            let blob = std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec();
            LocalFree(output.pbData as HLOCAL);
            Ok(blob)
        }
    }
}

/// Wraps the master key with DPAPI. Only available on Windows.
#[cfg(windows)]
pub fn wrap_with_dpapi(master: &MasterKey) -> Result<WrappedKey, String> {
    let blob = dpapi::protect(master.expose())?;
    Ok(WrappedKey {
        nonce: Vec::new(),
        data: blob,
    })
}

/// Unwraps the master key with DPAPI. Only available on Windows.
#[cfg(windows)]
pub fn unwrap_with_dpapi(wrapped: &WrappedKey) -> Result<MasterKey, String> {
    if !wrapped.nonce.is_empty() {
        return Err(
            "The vault key wrap does not match its protection mode; the file may have been modified."
                .into(),
        );
    }
    let plain = dpapi::unprotect(&wrapped.data).map_err(|_| {
        "Windows could not unprotect the vault key (DPAPI). The vault may have been created by a different Windows user or on another machine; use the master passphrase if one was set, or restore a backup.".to_owned()
    })?;
    let bytes: [u8; KEY_BYTES] = plain
        .as_slice()
        .try_into()
        .map_err(|_| "Integrity check failed")?;
    let mut plain = plain;
    wipe(&mut plain);
    Ok(MasterKey::from_bytes(bytes))
}

#[cfg(not(windows))]
pub fn wrap_with_dpapi(_master: &MasterKey) -> Result<WrappedKey, String> {
    Err("DPAPI key protection is only available on Windows; choose a master passphrase.".into())
}

#[cfg(not(windows))]
pub fn unwrap_with_dpapi(_wrapped: &WrappedKey) -> Result<MasterKey, String> {
    Err(
        "DPAPI key protection is only available on Windows; unlock with the master passphrase."
            .into(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seal_open_round_trip_and_tamper_detection() {
        let key = MasterKey::generate();
        let nonce = random_nonce();
        let aad = b"header";
        let sealed = seal(key.expose(), &nonce, b"secret value", aad).unwrap();
        let opened = open(key.expose(), &nonce, &sealed, aad).unwrap();
        assert_eq!(opened.as_slice(), b"secret value");

        // Ciphertext tampering is detected.
        let mut tampered = sealed.to_vec();
        tampered[0] ^= 0xff;
        assert!(open(key.expose(), &nonce, &tampered, aad).is_err());
        // AAD tampering is detected.
        assert!(open(key.expose(), &nonce, &sealed, b"other").is_err());
        // Wrong key is detected.
        let other = MasterKey::generate();
        assert!(open(other.expose(), &nonce, &sealed, aad).is_err());
        // Wrong nonce is detected.
        let other_nonce = random_nonce();
        assert!(open(key.expose(), &other_nonce, &sealed, aad).is_err());
    }

    #[test]
    fn nonces_are_unique_per_write() {
        let seen: std::collections::HashSet<[u8; NONCE_BYTES]> =
            (0..256).map(|_| random_nonce()).collect();
        assert_eq!(seen.len(), 256);
    }

    #[test]
    fn passphrase_wrap_round_trip_and_wrong_passphrase_fails() {
        let master = MasterKey::generate();
        let salt = random_salt();
        let aad = b"wrap-aad";
        let wrapped =
            wrap_with_passphrase(&master, "correct horse battery", &salt, 1_000, aad).unwrap();
        let unwrapped =
            unwrap_with_passphrase(&wrapped, "correct horse battery", &salt, 1_000, aad).unwrap();
        assert_eq!(unwrapped.expose(), master.expose());
        assert!(unwrap_with_passphrase(&wrapped, "wrong passphrase", &salt, 1_000, aad).is_err());
        assert!(
            unwrap_with_passphrase(&wrapped, "correct horse battery", &salt, 1_000, b"no").is_err()
        );
        // Short passphrases are rejected at wrap time.
        assert!(wrap_with_passphrase(&master, "short", &salt, 1_000, aad).is_err());
    }

    #[test]
    fn keyring_wrap_round_trip_needs_its_own_key_and_header() {
        let master = MasterKey::generate();
        let wrapped = wrap_with_keyring(&master, b"header").unwrap();
        assert_ne!(wrapped.data[..KEY_BYTES], master.expose()[..]);
        let opened = unwrap_with_keyring(&wrapped, b"header").unwrap();
        assert_eq!(opened.expose(), master.expose());
        assert!(unwrap_with_keyring(&wrapped, b"other").is_err());

        let other = wrap_with_keyring(&master, b"header").unwrap();
        let mixed = WrappedKey {
            nonce: other.nonce,
            data: wrapped.data.clone(),
        };
        assert!(unwrap_with_keyring(&mixed, b"header").is_err());

        system_key::store::forget(&keyring_account(&wrapped.nonce));
        assert!(unwrap_with_keyring(&wrapped, b"header")
            .err()
            .unwrap()
            .contains("no key for this vault"));
    }

    #[test]
    fn a_slow_keyring_does_not_hold_the_caller() {
        let waited = system_key::within(std::time::Duration::from_millis(20), || {
            std::thread::sleep(std::time::Duration::from_millis(400));
            Ok(())
        });
        assert_eq!(waited, Err(system_key::WAITING.into()));
        assert_eq!(
            system_key::within(std::time::Duration::from_secs(5), || Ok(7)),
            Ok(7)
        );
    }

    #[test]
    fn generated_keys_are_random_and_full_length() {
        let a = MasterKey::generate();
        let b = MasterKey::generate();
        assert_ne!(a.expose(), b.expose());
        assert_ne!(a.expose(), &[0u8; KEY_BYTES]);
        assert_eq!(a.expose().len(), KEY_BYTES);
    }

    #[cfg(windows)]
    #[test]
    fn dpapi_wrap_round_trip() {
        let master = MasterKey::generate();
        let wrapped = wrap_with_dpapi(&master).unwrap();
        assert!(wrapped.nonce.is_empty());
        let unwrapped = unwrap_with_dpapi(&wrapped).unwrap();
        assert_eq!(unwrapped.expose(), master.expose());
        // A truncated blob fails.
        let mut bad = wrapped.clone();
        bad.data.truncate(bad.data.len() / 2);
        assert!(unwrap_with_dpapi(&bad).is_err());
    }
}
