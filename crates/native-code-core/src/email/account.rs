//! Account presets and validation. Well-known providers are detected from
//! the address domain; anything else falls back to the conventional
//! `imap.<domain>` / `smtp.<domain>` hosts, and the form always allows a
//! fully manual configuration.
use super::types::{AccountInput, ServerConfig, TlsMode};

/// A detected server configuration for a provider.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Preset {
    pub label: &'static str,
    pub imap: ServerConfig,
    pub smtp: ServerConfig,
    /// Gmail and friends need an app password, not the account password.
    pub needs_app_password: bool,
    pub hint: &'static str,
}

fn preset(
    label: &'static str,
    imap_host: &str,
    smtp_host: &str,
    needs_app_password: bool,
    hint: &'static str,
) -> Preset {
    Preset {
        label,
        imap: ServerConfig::new(imap_host, 993, TlsMode::Tls),
        smtp: ServerConfig::new(smtp_host, 465, TlsMode::Tls),
        needs_app_password,
        hint,
    }
}

/// Detects a preset from an email address. Returns `None` when the domain
/// is unknown; callers then offer the generic guess.
pub fn detect_preset(address: &str) -> Option<Preset> {
    let domain = address
        .trim()
        .rsplit_once('@')
        .map(|(_, domain)| domain.to_ascii_lowercase())
        .unwrap_or_default();
    let domain = domain.trim_end_matches('.');
    let host = domain.strip_prefix("www.").unwrap_or(domain);
    match host {
        "gmail.com" | "googlemail.com" => Some(preset(
            "Gmail",
            "imap.gmail.com",
            "smtp.gmail.com",
            true,
            "Usa una contraseña de aplicación de Google (2FA activado).",
        )),
        "outlook.com" | "outlook.es" | "hotmail.com" | "hotmail.es" | "live.com" | "live.es"
        | "msn.com" | "office365.com" => Some(preset(
            "Outlook",
            "outlook.office365.com",
            "smtp.office365.com",
            false,
            "Microsoft 365: puede requerir OAuth; prueba con contraseña de aplicación.",
        )),
        "icloud.com" | "me.com" | "mac.com" => Some(preset(
            "iCloud",
            "imap.mail.me.com",
            "smtp.mail.me.com",
            true,
            "Genera una contraseña de app en appleid.apple.com.",
        )),
        "yahoo.com" | "yahoo.es" | "ymail.com" => Some(preset(
            "Yahoo",
            "imap.mail.yahoo.com",
            "smtp.mail.yahoo.com",
            true,
            "Yahoo exige contraseña de aplicación.",
        )),
        "aol.com" => Some(preset(
            "AOL",
            "imap.aol.com",
            "smtp.aol.com",
            true,
            "AOL exige contraseña de aplicación.",
        )),
        "zoho.com" | "zoho.eu" | "zohomail.com" => {
            Some(preset("Zoho", "imap.zoho.com", "smtp.zoho.com", false, ""))
        }
        "gmx.com" | "gmx.es" | "gmx.de" => {
            Some(preset("GMX", "imap.gmx.com", "mail.gmx.com", false, ""))
        }
        "yandex.com" | "yandex.ru" => Some(preset(
            "Yandex",
            "imap.yandex.com",
            "smtp.yandex.com",
            true,
            "Activa IMAP y usa contraseña de aplicación.",
        )),
        "fastmail.com" | "fastmail.fm" => Some(preset(
            "Fastmail",
            "imap.fastmail.com",
            "smtp.fastmail.com",
            true,
            "Genera una contraseña de aplicación en Fastmail.",
        )),
        "proton.me" | "protonmail.com" | "pm.me" => Some(Preset {
            label: "Proton Mail (Bridge)",
            imap: ServerConfig::new("127.0.0.1", 1143, TlsMode::StartTls),
            smtp: ServerConfig::new("127.0.0.1", 1025, TlsMode::StartTls),
            needs_app_password: false,
            hint: "Requiere Proton Mail Bridge en ejecución; usuario y contraseña del Bridge.",
        }),
        _ => None,
    }
}

/// The generic guess for an unknown domain: `imap.<domain>` / `smtp.<domain>`
/// with the conventional ports.
pub fn generic_preset(address: &str) -> Option<Preset> {
    let domain = address
        .trim()
        .rsplit_once('@')
        .map(|(_, domain)| domain.trim().to_ascii_lowercase())
        .filter(|domain| !domain.is_empty() && domain.contains('.'))?;
    Some(Preset {
        label: "Genérico",
        imap: ServerConfig::new(&format!("imap.{domain}"), 993, TlsMode::Tls),
        smtp: ServerConfig::new(&format!("smtp.{domain}"), 465, TlsMode::Tls),
        needs_app_password: false,
        hint: "Hosts convencionales; ajústalos si tu proveedor usa otros.",
    })
}

/// Validates the account form. Returns a normalized copy on success.
pub fn validate_account_input(
    input: &AccountInput,
    creating: bool,
) -> Result<AccountInput, String> {
    let mut out = input.clone();
    out.name = out.name.trim().to_owned();
    out.address = out.address.trim().to_ascii_lowercase();
    out.username = out.username.trim().to_owned();
    if out.name.is_empty() || out.name.chars().count() > 80 {
        return Err("Provide an account name between 1 and 80 characters.".into());
    }
    if !valid_address(&out.address) {
        return Err("Provide a valid email address (name@domain.tld).".into());
    }
    if out.username.is_empty() {
        // Most providers accept the full address as the IMAP username.
        out.username = out.address.clone();
    }
    if out.username.chars().count() > 320 {
        return Err("The username is too long.".into());
    }
    if creating && out.password.as_deref().is_none_or(str::is_empty) {
        return Err("Provide the account password or app password.".into());
    }
    if let Some(password) = &out.password {
        if password.len() > 4096 {
            return Err("The password is too long.".into());
        }
    }
    validate_server(&out.imap, "IMAP")?;
    validate_server(&out.smtp, "SMTP")?;
    Ok(out)
}

fn validate_server(server: &ServerConfig, kind: &str) -> Result<(), String> {
    if server.host.trim().is_empty() || server.host.chars().count() > 255 {
        return Err(format!("Provide the {kind} host."));
    }
    if server.host.contains(char::is_whitespace) {
        return Err(format!("The {kind} host cannot contain spaces."));
    }
    if server.port == 0 {
        return Err(format!("Provide the {kind} port."));
    }
    Ok(())
}

fn valid_address(address: &str) -> bool {
    let Some((local, domain)) = address.rsplit_once('@') else {
        return false;
    };
    !local.is_empty()
        && !local.contains(char::is_whitespace)
        && domain.contains('.')
        && !domain.starts_with('.')
        && !domain.ends_with('.')
        && !domain.contains(char::is_whitespace)
        && address.chars().count() <= 320
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_gmail() {
        let preset = detect_preset("User@Gmail.com").expect("gmail preset");
        assert_eq!(preset.imap.host, "imap.gmail.com");
        assert_eq!(preset.imap.port, 993);
        assert_eq!(preset.smtp.host, "smtp.gmail.com");
        assert!(preset.needs_app_password);
    }

    #[test]
    fn detects_outlook_and_icloud() {
        assert_eq!(
            detect_preset("a@hotmail.es").expect("outlook").imap.host,
            "outlook.office365.com"
        );
        assert_eq!(
            detect_preset("a@me.com").expect("icloud").imap.host,
            "imap.mail.me.com"
        );
    }

    #[test]
    fn proton_uses_bridge_ports() {
        let preset = detect_preset("a@proton.me").expect("proton");
        assert_eq!(preset.imap.port, 1143);
        assert_eq!(preset.smtp.port, 1025);
    }

    #[test]
    fn unknown_domain_falls_back_to_generic() {
        assert!(detect_preset("a@example.org").is_none());
        let generic = generic_preset("a@example.org").expect("generic");
        assert_eq!(generic.imap.host, "imap.example.org");
        assert_eq!(generic.smtp.host, "smtp.example.org");
        assert!(generic_preset("not-an-address").is_none());
    }

    #[test]
    fn validation_normalizes_and_defaults_username() {
        let input = AccountInput {
            name: "  Work  ".into(),
            address: "User@Example.COM".into(),
            username: String::new(),
            password: Some("secret".into()),
            imap: ServerConfig::new("imap.example.com", 993, TlsMode::Tls),
            smtp: ServerConfig::new("smtp.example.com", 587, TlsMode::StartTls),
            ..Default::default()
        };
        let out = validate_account_input(&input, true).expect("valid");
        assert_eq!(out.name, "Work");
        assert_eq!(out.address, "user@example.com");
        assert_eq!(out.username, "user@example.com");
    }

    #[test]
    fn validation_rejects_bad_input() {
        let base = AccountInput {
            name: "X".into(),
            address: "user@example.com".into(),
            username: "u".into(),
            password: Some("p".into()),
            imap: ServerConfig::new("imap.example.com", 993, TlsMode::Tls),
            smtp: ServerConfig::new("smtp.example.com", 465, TlsMode::Tls),
            ..Default::default()
        };
        let mut bad = base.clone();
        bad.address = "nope".into();
        assert!(validate_account_input(&bad, true).is_err());
        let mut bad = base.clone();
        bad.password = None;
        assert!(validate_account_input(&bad, true).is_err());
        // On edit an empty password keeps the stored secret.
        assert!(validate_account_input(&bad, false).is_ok());
        let mut bad = base.clone();
        bad.imap.port = 0;
        assert!(validate_account_input(&bad, true).is_err());
        let mut bad = base;
        bad.smtp.host = "bad host".into();
        assert!(validate_account_input(&bad, true).is_err());
    }
}
