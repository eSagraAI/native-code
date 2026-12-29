//! End-to-end vault tests against isolated temporary data directories.
//! No real secrets are used: every value is a fixture.
use super::service::{
    EntryInput, ExecInput, ExecMode, GeneratorOptions, RequestDecision, SecretRequestInput,
    VaultService,
};
use super::types::{EntryKind, KeyMode, Scope};
use std::sync::Arc;
use std::time::Duration;

const PASSPHRASE: &str = "fixture-master-passphrase";

fn service() -> (tempfile::TempDir, Arc<VaultService>) {
    let dir = tempfile::tempdir().unwrap();
    let service = Arc::new(VaultService::start(dir.path().join("vault")).unwrap());
    (dir, service)
}

fn unlocked_service() -> (tempfile::TempDir, Arc<VaultService>) {
    let (dir, service) = service();
    service
        .initialize(KeyMode::Passphrase, Some(PASSPHRASE))
        .unwrap();
    (dir, service)
}

fn entry(name: &str, value: &str) -> EntryInput {
    EntryInput {
        name: name.into(),
        kind: EntryKind::ApiKey,
        value: Some(value.into()),
        notes: "fixture".into(),
        tags: vec!["test".into()],
        scope: Scope::Global,
    }
}

#[test]
fn lifecycle_lock_unlock_and_crud() {
    let (_dir, service) = unlocked_service();
    assert!(!service.status().locked);
    let view = service
        .add_entry(entry("OpenAI", "example-key-0001"))
        .unwrap();
    assert_eq!(view.name, "OpenAI");
    assert!(!serde_json::to_string(&view)
        .unwrap()
        .contains("example-key-0001"));

    // Duplicate names are rejected.
    assert!(service
        .add_entry(entry("OpenAI", "example-key-0007"))
        .is_err());

    // List filters without values.
    let all = service.list(None, None, None).unwrap();
    assert_eq!(all.len(), 1);
    let filtered = service.list(Some("openai"), None, None).unwrap();
    assert_eq!(filtered.len(), 1);
    assert!(service.list(Some("nope"), None, None).unwrap().is_empty());
    let by_kind = service.list(None, Some(EntryKind::Password), None).unwrap();
    assert!(by_kind.is_empty());

    // Reveal returns the value to the UI and marks last use.
    let value = service.reveal(&view.id).unwrap();
    assert_eq!(value.as_str(), "example-key-0001");
    let listed = service.list(None, None, None).unwrap();
    assert!(listed[0].last_used_ms.is_some());

    // Update keeps the value when none is given.
    let mut update = entry("OpenAI prod", "");
    update.value = None;
    let updated = service.update_entry(&view.id, update).unwrap();
    assert_eq!(updated.name, "OpenAI prod");
    assert_eq!(
        service.reveal(&view.id).unwrap().as_str(),
        "example-key-0001"
    );

    // Lock wipes the state; wrong passphrase fails; correct one reopens.
    service.lock();
    assert!(service.status().locked);
    assert!(service.list(None, None, None).is_err());
    assert!(service.unlock(Some("wrong-passphrase")).is_err());
    service.unlock(Some(PASSPHRASE)).unwrap();
    assert_eq!(service.list(None, None, None).unwrap().len(), 1);

    // Delete removes the entry.
    service.delete_entry(&view.id).unwrap();
    assert!(service.list(None, None, None).unwrap().is_empty());
    assert!(service.delete_entry(&view.id).is_err());
}

#[test]
fn the_file_on_disk_never_contains_plaintext_secrets() {
    let (dir, service) = unlocked_service();
    service
        .add_entry(entry("GitHub", "example-token-0002"))
        .unwrap();
    let path = dir.path().join("vault").join("vault.ncv");
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(!text.contains("example-token-0002"));
    assert!(text.contains("native-code-vault"));
    // A fresh service over the same directory sees an initialized, locked vault.
    let reopened = VaultService::start(dir.path().join("vault")).unwrap();
    let status = reopened.status();
    assert!(status.initialized);
    assert!(status.locked);
    assert_eq!(status.key_mode, Some(KeyMode::Passphrase));
    reopened.unlock(Some(PASSPHRASE)).unwrap();
    assert_eq!(reopened.list(None, None, None).unwrap().len(), 1);
}

#[test]
fn tampering_with_the_file_is_detected() {
    use base64::Engine;
    let (dir, service) = unlocked_service();
    service
        .add_entry(entry("GitHub", "example-token-0002"))
        .unwrap();
    service.lock();
    let path = dir.path().join("vault").join("vault.ncv");
    let original = std::fs::read_to_string(&path).unwrap();

    // Corrupt one byte inside the base64 payload ciphertext, keeping the JSON
    // valid, so the GCM tag check must catch it.
    let mut envelope: super::types::Envelope = serde_json::from_str(&original).unwrap();
    let mut data = base64::engine::general_purpose::STANDARD
        .decode(&envelope.payload.data)
        .unwrap();
    data[0] ^= 0xff;
    envelope.payload.data = base64::engine::general_purpose::STANDARD.encode(&data);
    std::fs::write(&path, serde_json::to_string_pretty(&envelope).unwrap()).unwrap();
    let error = service.unlock(Some(PASSPHRASE)).unwrap_err();
    assert!(error.contains("integrity"), "unexpected error: {error}");

    // Corrupting the header (key mode) is also detected: the header is bound
    // to the ciphertext as AAD and to the key wrap.
    let mut header_tampered: super::types::Envelope = serde_json::from_str(&original).unwrap();
    header_tampered.header.key_mode = KeyMode::Dpapi;
    std::fs::write(
        &path,
        serde_json::to_string_pretty(&header_tampered).unwrap(),
    )
    .unwrap();
    let error = service.unlock(Some(PASSPHRASE)).unwrap_err();
    let lower = error.to_lowercase();
    assert!(
        lower.contains("integrity")
            || lower.contains("dpapi")
            || lower.contains("passphrase")
            || lower.contains("modified"),
        "unexpected error: {error}"
    );
}

#[test]
fn vault_never_auto_locks_after_inactivity() {
    let (_dir, service) = unlocked_service();
    service
        .add_entry(entry("GitHub", "example-token-0002"))
        .unwrap();
    // Legacy callers can still set the old value, but the normal desktop vault
    // never locks itself after inactivity.
    service.set_auto_lock_minutes(5).unwrap();
    assert_eq!(service.status().auto_lock_minutes, 0);
    service.force_idle_for_test(Duration::from_secs(6 * 60));
    assert!(!service.tick());
    assert!(!service.status().locked);
    assert_eq!(service.list(None, None, None).unwrap().len(), 1);
}

#[test]
fn request_flow_grants_a_handle_and_exec_redacts_the_value() {
    let (_dir, service) = unlocked_service();
    let worker = {
        let service = service.clone();
        std::thread::spawn(move || {
            service.request_secret(
                7,
                SecretRequestInput {
                    name: "OpenAI".into(),
                    kind: EntryKind::ApiKey,
                    description: "Production key".into(),
                    reason: "Call the API for this task".into(),
                    scope: Scope::Global,
                    ttl_seconds: 600,
                    env_name: Some("OPENAI_API_KEY".into()),
                    machine: None,
                },
                Duration::from_secs(30),
            )
        })
    };
    // The UI polls until the request appears, then approves it.
    let request = wait_for_request(&service);
    assert_eq!(request.name, "OpenAI");
    assert_eq!(request.session, 7);
    service
        .resolve_request(
            &request.id,
            RequestDecision::Approve {
                value: "example-secret-0003".into(),
                save: true,
                ttl_seconds: 600,
                env_name: "OPENAI_API_KEY".into(),
            },
        )
        .unwrap();
    let outcome = worker.join().unwrap().unwrap();
    assert_eq!(outcome.status, "approved");
    assert!(outcome.saved);
    assert!(outcome.handle.starts_with("vh_"));
    // The outcome never contains the value.
    let encoded = serde_json::to_string(&outcome).unwrap();
    assert!(!encoded.contains("example-secret-0003"));

    // The saved entry exists with metadata only.
    let entries = service.list(None, None, None).unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].name, "OpenAI");

    // vault_exec injects the secret and redacts it from the output.
    let command = if cfg!(windows) {
        "echo %OPENAI_API_KEY%"
    } else {
        "echo $OPENAI_API_KEY"
    };
    let result = service
        .exec_with_handle(
            7,
            ExecInput {
                handle: outcome.handle.clone(),
                command: command.into(),
                mode: ExecMode::Env,
                env_name: None,
                cwd: None,
                timeout_seconds: Some(30),
            },
        )
        .unwrap();
    assert!(!result.stdout.contains("example-secret-0003"));
    assert!(
        result.stdout.contains("[redacted]"),
        "stdout: {}",
        result.stdout
    );

    // File mode points at a temporary file that is gone afterwards.
    let command = if cfg!(windows) {
        "type %VAULT_SECRET_FILE%"
    } else {
        "cat $VAULT_SECRET_FILE"
    };
    let result = service
        .exec_with_handle(
            7,
            ExecInput {
                handle: outcome.handle.clone(),
                command: command.into(),
                mode: ExecMode::File,
                env_name: None,
                cwd: None,
                timeout_seconds: Some(30),
            },
        )
        .unwrap();
    assert!(!result.stdout.contains("example-secret-0003"));
    assert!(result.stdout.contains("[redacted]"));

    // Another session cannot use the handle.
    assert!(service
        .exec_with_handle(
            8,
            ExecInput {
                handle: outcome.handle.clone(),
                command: "echo hi".into(),
                mode: ExecMode::Env,
                env_name: None,
                cwd: None,
                timeout_seconds: Some(5),
            },
        )
        .is_err());

    // Forget revokes it for the owning session.
    assert!(service.forget_handle(7, &outcome.handle).unwrap());
    assert!(service
        .exec_with_handle(
            7,
            ExecInput {
                handle: outcome.handle.clone(),
                command: "echo hi".into(),
                mode: ExecMode::Env,
                env_name: None,
                cwd: None,
                timeout_seconds: Some(5),
            },
        )
        .is_err());
}

#[test]
fn denied_and_expired_requests_fail_without_a_handle() {
    let (_dir, service) = unlocked_service();
    let worker = {
        let service = service.clone();
        std::thread::spawn(move || {
            service.request_secret(
                3,
                SecretRequestInput {
                    name: "Stripe".into(),
                    kind: EntryKind::Token,
                    description: String::new(),
                    reason: "Billing report".into(),
                    scope: Scope::Global,
                    ttl_seconds: 600,
                    env_name: None,
                    machine: None,
                },
                Duration::from_secs(30),
            )
        })
    };
    let request = wait_for_request(&service);
    service
        .resolve_request(&request.id, RequestDecision::Deny)
        .unwrap();
    let error = worker.join().unwrap().unwrap_err();
    assert!(error.contains("denied"));

    // Expired handles stop working.
    let worker = {
        let service = service.clone();
        std::thread::spawn(move || {
            service.request_secret(
                3,
                SecretRequestInput {
                    name: "Stripe".into(),
                    kind: EntryKind::Token,
                    description: String::new(),
                    reason: "Billing report".into(),
                    scope: Scope::Global,
                    ttl_seconds: 600,
                    env_name: None,
                    machine: None,
                },
                Duration::from_secs(30),
            )
        })
    };
    let request = wait_for_request(&service);
    service
        .resolve_request(
            &request.id,
            RequestDecision::Approve {
                value: "example-secret-0004".into(),
                save: false,
                ttl_seconds: 600,
                env_name: "STRIPE_TOKEN".into(),
            },
        )
        .unwrap();
    let outcome = worker.join().unwrap().unwrap();
    assert!(!outcome.saved);
    assert!(service.list(None, None, None).unwrap().is_empty());
    service.force_expire_handles_for_test();
    let error = service
        .exec_with_handle(
            3,
            ExecInput {
                handle: outcome.handle,
                command: "echo hi".into(),
                mode: ExecMode::Env,
                env_name: None,
                cwd: None,
                timeout_seconds: Some(5),
            },
        )
        .unwrap_err();
    assert!(error.contains("expired"));
}

#[test]
fn locked_vault_fails_requests_fast() {
    let (_dir, service) = unlocked_service();
    service.lock();
    let error = service
        .request_secret(
            1,
            SecretRequestInput {
                name: "X".into(),
                kind: EntryKind::Custom,
                description: String::new(),
                reason: "test".into(),
                scope: Scope::Global,
                ttl_seconds: 600,
                env_name: None,
                machine: None,
            },
            Duration::from_secs(5),
        )
        .unwrap_err();
    assert!(error.contains("not available"));
}

#[test]
fn export_import_round_trip_with_passphrase() {
    let (dir, service) = unlocked_service();
    service.add_entry(entry("One", "fixture-value-1")).unwrap();
    service.add_entry(entry("Two", "fixture-value-2")).unwrap();
    let export = dir.path().join("export.ncv");
    let report = service
        .export_to(&export, Some("export-passphrase"))
        .unwrap();
    assert_eq!(report.entries, 2);
    let text = std::fs::read_to_string(&export).unwrap();
    assert!(!text.contains("fixture-value-1"));
    assert!(text.contains("native-code-vault-export"));

    // Import into a fresh vault: wrong passphrase fails, correct one merges.
    let other_dir = tempfile::tempdir().unwrap();
    let other = VaultService::start(other_dir.path().join("vault")).unwrap();
    other
        .initialize(KeyMode::Passphrase, Some(PASSPHRASE))
        .unwrap();
    assert!(other.import_from(&export, Some("wrong-pass")).is_err());
    let report = other
        .import_from(&export, Some("export-passphrase"))
        .unwrap();
    assert_eq!(report.added, 2);
    assert_eq!(other.list(None, None, None).unwrap().len(), 2);
    // Re-importing skips existing ids.
    let report = other
        .import_from(&export, Some("export-passphrase"))
        .unwrap();
    assert_eq!(report.added, 0);
    assert_eq!(report.skipped, 2);
}

#[test]
fn password_generator_respects_classes_and_length() {
    let (_dir, service) = unlocked_service();
    let password = service
        .generate_password(&GeneratorOptions {
            length: 32,
            ..Default::default()
        })
        .unwrap();
    assert_eq!(password.chars().count(), 32);
    assert!(password.chars().any(|c| c.is_ascii_uppercase()));
    assert!(password.chars().any(|c| c.is_ascii_lowercase()));
    assert!(password.chars().any(|c| c.is_ascii_digit()));
    assert!(password.chars().any(|c| "!#$%&*+-=?@^".contains(c)));
    // No ambiguous characters by default.
    assert!(!password.chars().any(|c| "il1Lo0O`~".contains(c)));
    // A single class still works.
    let digits = service
        .generate_password(&GeneratorOptions {
            length: 12,
            upper: false,
            lower: false,
            digits: true,
            symbols: false,
            avoid_ambiguous: false,
        })
        .unwrap();
    assert!(digits.chars().all(|c| c.is_ascii_digit()));
    // No classes is an error.
    assert!(service
        .generate_password(&GeneratorOptions {
            length: 12,
            upper: false,
            lower: false,
            digits: false,
            symbols: false,
            avoid_ambiguous: false,
        })
        .is_err());
}

#[test]
fn passphrase_change_rewraps_the_same_master_key() {
    let (_dir, service) = unlocked_service();
    service.add_entry(entry("One", "fixture-value-1")).unwrap();
    assert!(service
        .change_passphrase("wrong-current", "new-passphrase-1")
        .is_err());
    service
        .change_passphrase(PASSPHRASE, "new-passphrase-1")
        .unwrap();
    service.lock();
    assert!(service.unlock(Some(PASSPHRASE)).is_err());
    service.unlock(Some("new-passphrase-1")).unwrap();
    assert_eq!(
        service
            .reveal(&service.list(None, None, None).unwrap()[0].id)
            .unwrap()
            .as_str(),
        "fixture-value-1"
    );
}

#[test]
fn tool_execution_never_returns_values() {
    let (_dir, service) = unlocked_service();
    service.add_entry(entry("One", "fixture-value-1")).unwrap();
    let status =
        super::tools::execute("vault_status", &serde_json::json!({}), &service, 1).unwrap();
    assert!(status.contains("\"locked\":false"));
    assert!(!status.contains("fixture-value-1"));
    let list = super::tools::execute("vault_list", &serde_json::json!({}), &service, 1).unwrap();
    assert!(list.contains("One"));
    assert!(!list.contains("fixture-value-1"));
    let docs = super::tools::execute("vault_docs", &serde_json::json!({}), &service, 1).unwrap();
    assert!(docs.contains("vault_request"));
    assert!(super::tools::execute("vault_bogus", &serde_json::json!({}), &service, 1).is_err());
    // A vault that is not available (legacy migration or DPAPI error) fails
    // with an actionable error instead of asking the user to unlock it.
    service.lock();
    let error =
        super::tools::execute("vault_list", &serde_json::json!({}), &service, 1).unwrap_err();
    assert!(error.contains("not available"));
}

#[test]
fn approving_an_existing_entry_grants_a_handle_without_retyping_the_secret() {
    let (_dir, service) = unlocked_service();
    let saved = service
        .add_entry(entry("Existing OpenAI", "existing-secret-0006"))
        .unwrap();
    let worker = {
        let service = service.clone();
        std::thread::spawn(move || {
            service.request_secret(
                12,
                SecretRequestInput {
                    name: "OpenAI".into(),
                    kind: EntryKind::ApiKey,
                    description: String::new(),
                    reason: "Use the saved production key".into(),
                    scope: Scope::Global,
                    ttl_seconds: 600,
                    env_name: Some("OPENAI_API_KEY".into()),
                    machine: None,
                },
                Duration::from_secs(30),
            )
        })
    };
    let request = wait_for_request(&service);
    service
        .resolve_request(
            &request.id,
            RequestDecision::ApproveExisting {
                entry_id: saved.id.clone(),
                ttl_seconds: 600,
                env_name: "OPENAI_API_KEY".into(),
            },
        )
        .unwrap();
    let outcome = worker.join().unwrap().unwrap();
    assert_eq!(outcome.status, "approved");
    assert_eq!(outcome.entry_id.as_deref(), Some(saved.id.as_str()));
    assert_eq!(outcome.name, "Existing OpenAI");
    // No duplicate entry was created and no value travelled in the outcome.
    assert_eq!(service.list(None, None, None).unwrap().len(), 1);
    let encoded = serde_json::to_string(&outcome).unwrap();
    assert!(!encoded.contains("existing-secret-0006"));
    // The handle uses the existing entry and output is redacted.
    let command = if cfg!(windows) {
        "echo %OPENAI_API_KEY%"
    } else {
        "echo $OPENAI_API_KEY"
    };
    let result = service
        .exec_with_handle(
            12,
            ExecInput {
                handle: outcome.handle,
                command: command.into(),
                mode: ExecMode::Env,
                env_name: None,
                cwd: None,
                timeout_seconds: Some(30),
            },
        )
        .unwrap();
    assert!(!result.stdout.contains("existing-secret-0006"));
    assert!(result.stdout.contains("[redacted]"));
}

#[cfg(windows)]
#[test]
fn dpapi_vault_is_ready_at_start_and_legacy_passphrase_migrates_non_destructively() {
    // A fresh DPAPI vault is created by ensure_ready and is immediately usable.
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("vault");
    let service = VaultService::start(root.clone()).unwrap();
    assert!(!service.status().initialized);
    service.ensure_ready().unwrap();
    assert!(!service.status().migration_required);
    assert!(!service.status().locked);
    let saved = service
        .add_entry(entry("Connectors", "connector-secret-0007"))
        .unwrap();

    // Restarting the app auto-unlocks the existing DPAPI vault.
    let reopened = VaultService::start(root.clone()).unwrap();
    let status = reopened.status();
    assert!(status.initialized);
    assert!(!status.locked);
    assert_eq!(status.key_mode, Some(KeyMode::Dpapi));
    assert_eq!(reopened.list(None, None, None).unwrap().len(), 1);
    assert_eq!(
        reopened.reveal(&saved.id).unwrap().as_str(),
        "connector-secret-0007"
    );

    // A legacy passphrase vault stays untouched until the one-time migration.
    let legacy_dir = tempfile::tempdir().unwrap();
    let legacy_root = legacy_dir.path().join("vault");
    let legacy = VaultService::start(legacy_root.clone()).unwrap();
    legacy
        .initialize(KeyMode::Passphrase, Some(PASSPHRASE))
        .unwrap();
    legacy
        .add_entry(entry("Mail", "legacy-secret-0008"))
        .unwrap();
    drop(legacy);
    let before = std::fs::read(legacy_root.join("vault.ncv")).unwrap();

    let migrated = VaultService::start(legacy_root.clone()).unwrap();
    let status = migrated.status();
    assert!(status.initialized);
    assert!(status.migration_required);
    assert!(status.locked);
    assert!(migrated
        .migrate_passphrase_to_dpapi("wrong-passphrase")
        .is_err());
    assert_eq!(
        std::fs::read(legacy_root.join("vault.ncv")).unwrap(),
        before,
        "a failed migration must not modify the original vault"
    );

    migrated.migrate_passphrase_to_dpapi(PASSPHRASE).unwrap();
    let status = migrated.status();
    assert!(!status.migration_required);
    assert!(!status.locked);
    assert_eq!(status.key_mode, Some(KeyMode::Dpapi));
    let entries = migrated.list(None, None, None).unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(
        migrated.reveal(&entries[0].id).unwrap().as_str(),
        "legacy-secret-0008"
    );
    // The backup is the original encrypted envelope (no plaintext secret).
    let backup = std::fs::read_to_string(legacy_root.join("vault.ncv.passphrase.bak")).unwrap();
    assert!(!backup.contains("legacy-secret-0008"));
    let current = std::fs::read_to_string(legacy_root.join("vault.ncv")).unwrap();
    assert!(!current.contains("legacy-secret-0008"));
    let envelope: super::types::Envelope = serde_json::from_str(&current).unwrap();
    assert_eq!(envelope.header.key_mode, KeyMode::Dpapi);
    assert!(envelope.header.kdf.is_none());

    // The next plain startup sees the migrated DPAPI vault unlocked, no prompt.
    let after = VaultService::start(legacy_root).unwrap();
    assert!(!after.status().migration_required);
    assert!(!after.status().locked);
    assert_eq!(after.list(None, None, None).unwrap().len(), 1);
}

#[cfg(not(windows))]
#[test]
fn keyring_vault_is_ready_at_start_and_keeps_secrets_out_of_the_file() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("vault");
    let service = VaultService::start(root.clone()).unwrap();
    assert!(!service.status().initialized);
    service.ensure_ready().unwrap();
    let saved = service
        .add_entry(entry("Connectors", "connector-secret-0007"))
        .unwrap();
    assert_eq!(service.status().key_mode, Some(KeyMode::Keyring));
    let text = std::fs::read_to_string(root.join("vault.ncv")).unwrap();
    assert!(!text.contains("connector-secret-0007"));
    use std::os::unix::fs::PermissionsExt;
    let mode = std::fs::metadata(root.join("vault.ncv"))
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o600);

    let reopened = VaultService::start(root.clone()).unwrap();
    let status = reopened.status();
    assert!(status.initialized && !status.locked && !status.migration_required);
    assert_eq!(
        reopened.reveal(&saved.id).unwrap().as_str(),
        "connector-secret-0007"
    );

    // Without the keyring the same file stays shut and is left untouched.
    let text = std::fs::read_to_string(root.join("vault.ncv")).unwrap();
    super::system_key::store::ABSENT.with(|absent| absent.set(true));
    let shut = VaultService::start(root.clone()).unwrap();
    super::system_key::store::ABSENT.with(|absent| absent.set(false));
    assert!(shut.status().locked);
    assert!(shut.status().notice.unwrap().contains("keyring"));
    assert!(shut.reveal(&saved.id).is_err());
    assert_eq!(
        std::fs::read_to_string(root.join("vault.ncv")).unwrap(),
        text
    );
    shut.unlock(None).unwrap();
    assert!(!shut.status().locked);
}

#[cfg(not(windows))]
#[test]
fn without_a_keyring_a_master_passphrase_protects_the_vault() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("vault");
    let service = VaultService::start(root.clone()).unwrap();
    super::system_key::store::ABSENT.with(|absent| absent.set(true));
    let error = service.ensure_ready().unwrap_err();
    super::system_key::store::ABSENT.with(|absent| absent.set(false));
    assert!(error.contains("master passphrase"), "{error}");
    assert!(!service.status().initialized);
    assert!(!root.join("vault.ncv").exists());

    service
        .initialize(KeyMode::Passphrase, Some(PASSPHRASE))
        .unwrap();
    service
        .add_entry(entry("Mail", "mail-secret-0009"))
        .unwrap();
    drop(service);
    let reopened = VaultService::start(root).unwrap();
    let status = reopened.status();
    assert!(status.needs_passphrase() && !status.migration_required);
    assert!(reopened.unlock(Some("wrong-passphrase")).is_err());
    reopened.unlock(Some(PASSPHRASE)).unwrap();
    assert!(!reopened.status().needs_passphrase());
    assert_eq!(reopened.list(None, None, None).unwrap().len(), 1);
}

fn wait_for_request(service: &VaultService) -> super::service::PendingRequestView {
    for _ in 0..200 {
        let pending = service.pending_requests();
        if let Some(request) = pending.into_iter().next() {
            return request;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("the secret request never appeared");
}

/// Full agent flow over the real loopback wire: real service on an isolated
/// temp directory, real TCP capability socket, real JSON frames, real crypto
/// on disk. A resolver thread plays the native form's user.
#[test]
fn end_to_end_agent_flow_over_the_loopback_wire() {
    let (_dir, service) = unlocked_service();
    service.add_entry(entry("One", "fixture-value-1")).unwrap();
    let session = 42;
    let handler_service = service.clone();
    let server = crate::vault_bridge::Server::start_with(
        session,
        Arc::new(move |tool, args| super::tools::execute(tool, args, &handler_service, session)),
    )
    .unwrap();

    // vault_status over the wire.
    let status =
        crate::vault_bridge::call_for_test(&server, "vault_status", serde_json::json!({})).unwrap();
    assert!(status.contains("\"locked\":false"), "status: {status}");
    assert!(!status.contains("fixture-value-1"));

    // vault_list over the wire: metadata only.
    let list =
        crate::vault_bridge::call_for_test(&server, "vault_list", serde_json::json!({})).unwrap();
    assert!(list.contains("One"), "list: {list}");
    assert!(!list.contains("fixture-value-1"));

    // vault_request over the wire; the resolver thread approves like the form.
    let resolver = {
        let service = service.clone();
        std::thread::spawn(move || {
            let request = wait_for_request(&service);
            service
                .resolve_request(
                    &request.id,
                    RequestDecision::Approve {
                        value: "example-secret-0005".into(),
                        save: true,
                        ttl_seconds: 600,
                        env_name: "WIRE_KEY".into(),
                    },
                )
                .unwrap();
        })
    };
    let outcome = crate::vault_bridge::call_for_test(
        &server,
        "vault_request",
        serde_json::json!({"name": "Wire", "kind": "api_key", "reason": "end-to-end test"}),
    )
    .unwrap();
    resolver.join().unwrap();
    let outcome: serde_json::Value = serde_json::from_str(&outcome).unwrap();
    assert_eq!(outcome["status"], "approved");
    assert!(!outcome.to_string().contains("example-secret-0005"));
    let handle = outcome["handle"].as_str().unwrap().to_owned();

    // vault_exec over the wire: the secret is injected and redacted.
    let command = if cfg!(windows) {
        "echo %WIRE_KEY%"
    } else {
        "echo $WIRE_KEY"
    };
    let exec = crate::vault_bridge::call_for_test(
        &server,
        "vault_exec",
        serde_json::json!({"handle": handle, "command": command}),
    )
    .unwrap();
    assert!(exec.contains("[redacted]"), "exec: {exec}");
    assert!(!exec.contains("example-secret-0005"));

    // vault_forget over the wire revokes the handle.
    let forgot = crate::vault_bridge::call_for_test(
        &server,
        "vault_forget",
        serde_json::json!({"handle": handle}),
    )
    .unwrap();
    assert!(forgot.contains("true"), "forget: {forgot}");
    let exec = crate::vault_bridge::call_for_test(
        &server,
        "vault_exec",
        serde_json::json!({"handle": outcome["handle"].as_str().unwrap(), "command": "echo hi"}),
    );
    assert!(exec.is_err());

    // Unknown tools and bad frames are rejected over the wire.
    assert!(
        crate::vault_bridge::call_for_test(&server, "vault_bogus", serde_json::json!({})).is_err()
    );
}
