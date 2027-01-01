//! Remote host connections. The renderer receives machine metadata, never the
//! saved bearer credential. Workspace requests never fall back to local calls.
pub mod attachments;
pub mod protocol;
pub mod relay;
mod ssh;
pub mod ssh_askpass;

use ssh::{Job, Tunnel, Tunnels};
pub use ssh::{JobView, Prompt, SshTarget};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, RwLock};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

pub struct Connections {
    data_dir: PathBuf,
    store: Mutex<()>,
    tunnels: Tunnels,
    jobs: Mutex<HashMap<String, Arc<Job>>>,
    /// Account auth + machine registry for the relay. `None` in tests and when
    /// the account service is unavailable (relay pairing then stays inert).
    relay_auth: Mutex<Option<Arc<dyn relay::RelayAuth>>>,
    relay_links: Mutex<HashMap<String, Arc<relay::RelayLink>>>,
    relay_timing: Mutex<relay::RelayTiming>,
}

impl Connections {
    /// Uses the same connection store as the Tauri desktop.
    pub fn new(data_dir: impl AsRef<Path>) -> Self {
        Self {
            data_dir: data_dir.as_ref().to_owned(),
            store: Mutex::new(()),
            tunnels: Tunnels::default(),
            jobs: Mutex::new(HashMap::new()),
            relay_auth: Mutex::new(None),
            relay_links: Mutex::new(HashMap::new()),
            relay_timing: Mutex::new(relay::RelayTiming::default()),
        }
    }

    fn store_path(&self) -> PathBuf {
        self.data_dir.join("remote-machines.json")
    }

    pub fn machine_for_environment(&self, environment_id: &str) -> Result<Machine, String> {
        self.list()?
            .into_iter()
            .find(|machine| machine.environment_id == environment_id)
            .ok_or_else(|| "Machine is no longer connected".into())
    }

    /// Installs the account service the relay transport authenticates with.
    /// Without it, relay-paired machines fail with a clear "not signed in" error.
    pub fn set_relay_auth(&self, auth: Arc<dyn relay::RelayAuth>) {
        *self.relay_auth.lock().unwrap_or_else(|e| e.into_inner()) = Some(auth);
    }

    /// Test-only timing overrides (short connect/backoff/ping).
    pub fn set_relay_timing(&self, timing: relay::RelayTiming) {
        *self.relay_timing.lock().unwrap_or_else(|e| e.into_inner()) = timing;
    }

    pub fn shutdown(&self) {
        if let Ok(jobs) = self.jobs.lock() {
            for job in jobs.values() {
                job.cancel();
            }
        }
        self.tunnels.clear();
        if let Ok(mut links) = self.relay_links.lock() {
            for (_, link) in links.drain() {
                link.shutdown();
            }
        }
    }
    fn job(&self, id: &str) -> Result<Arc<Job>, String> {
        self.jobs
            .lock()
            .map_err(|_| "Connection setup is unavailable")?
            .get(id)
            .cloned()
            .ok_or_else(|| "Connection setup has expired".into())
    }
}

impl std::fmt::Debug for Connections {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Connections")
            .field("data_dir", &self.data_dir)
            .finish_non_exhaustive()
    }
}

impl Drop for Connections {
    fn drop(&mut self) {
        self.shutdown();
    }
}

static DEFAULT_CONNECTIONS: OnceLock<RwLock<Option<Arc<Connections>>>> = OnceLock::new();

/// Installs the shared transport used by path-based workspace services.
pub fn set_default_connections(connections: Arc<Connections>) {
    let slot = DEFAULT_CONNECTIONS.get_or_init(|| RwLock::new(None));
    *slot
        .write()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(connections);
}

pub fn default_connections() -> Result<Arc<Connections>, String> {
    DEFAULT_CONNECTIONS
        .get_or_init(|| RwLock::new(None))
        .read()
        .map_err(|_| "Remote connections are unavailable")?
        .clone()
        .ok_or_else(|| "Remote connections are unavailable".into())
}

pub const REMOTE_PATH_PREFIX: &str = "remote://";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemotePath {
    pub environment_id: String,
    pub host_path: String,
}

/// Qualifies a host path without losing Windows drive letters or UNC roots.
pub fn remote_path(environment_id: &str, host_path: &str) -> String {
    let path = host_path.replace('\\', "/");
    let path = if path.starts_with("//") {
        &path[1..]
    } else {
        path.trim_start_matches('/')
    };
    format!("{REMOTE_PATH_PREFIX}{environment_id}/{path}")
}

pub fn parse_remote_path(path: &str) -> Option<RemotePath> {
    let path = path.strip_prefix(REMOTE_PATH_PREFIX)?.replace('\\', "/");
    let (environment_id, host_path) = path.split_once('/')?;
    if environment_id.is_empty() {
        return None;
    }
    let bytes = host_path.as_bytes();
    let drive = bytes.len() >= 2
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && (bytes.len() == 2 || bytes[2] == b'/');
    Some(RemotePath {
        environment_id: environment_id.into(),
        host_path: if drive {
            host_path.into()
        } else {
            format!("/{host_path}")
        },
    })
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct StoredMachine {
    id: String,
    name: String,
    endpoint: String,
    environment_id: String,
    token: String,
    #[serde(default)]
    ssh: Option<SshTarget>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    paused: bool,
    /// Relay pairing: machine UUID and pinned X25519 host public key. When set
    /// the machine is reached through the relay instead of SSH/URL.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    relay: Option<relay::RelayBinding>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    relay_online: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    last_seen_at: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Machine {
    pub id: String,
    pub name: String,
    pub endpoint: String,
    pub environment_id: String,
    pub ssh: Option<SshTarget>,
    /// The person disconnected it here; it stays paired and keeps working.
    #[serde(default)]
    pub paused: bool,
    /// Set when this machine is paired through the relay.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relay: Option<relay::RelayBinding>,
    /// Last known relay presence from `GET /v1/machines`, when available.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relay_online: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_seen_at: Option<String>,
}

impl StoredMachine {
    fn public(&self) -> Machine {
        Machine {
            id: self.id.clone(),
            name: self.name.clone(),
            endpoint: self.endpoint.clone(),
            environment_id: self.environment_id.clone(),
            ssh: self.ssh.clone(),
            paused: self.paused,
            relay: self.relay.clone(),
            relay_online: self.relay_online,
            last_seen_at: self.last_seen_at.clone(),
        }
    }
}

fn endpoint(value: &str) -> Result<String, String> {
    let url = url::Url::parse(value.trim()).map_err(|_| "Enter a valid host URL")?;
    let host = url.host_str().ok_or("Host URL has no hostname")?;
    let loopback = host == "localhost"
        || host
            .trim_matches(['[', ']'])
            .parse::<std::net::IpAddr>()
            .is_ok_and(|ip| ip.is_loopback());
    if !(url.scheme() == "https" || (url.scheme() == "http" && loopback)) {
        return Err("Use HTTPS, or an HTTP loopback address forwarded through SSH".into());
    }
    if !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
        || url.path() != "/"
    {
        return Err("Host URL must contain only the scheme, hostname, and port".into());
    }
    Ok(url.as_str().trim_end_matches('/').to_string())
}

fn read(path: &Path) -> Result<Vec<StoredMachine>, String> {
    match std::fs::read(path) {
        Ok(bytes) => {
            serde_json::from_slice(&bytes).map_err(|_| "Remote connection store is invalid".into())
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(error) => Err(error.to_string()),
    }
}

fn write(path: &Path, machines: &[StoredMachine]) -> Result<(), String> {
    let parent = path.parent().ok_or("Missing connection directory")?;
    std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    let temporary = parent.join(format!("remote-machines-{}.tmp", uuid::Uuid::new_v4()));
    let result = (|| -> Result<(), String> {
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(&temporary).map_err(|e| e.to_string())?;
        file.write_all(&serde_json::to_vec(machines).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
        file.sync_all().map_err(|e| e.to_string())?;
        std::fs::rename(&temporary, path).map_err(|e| e.to_string())?;
        Ok(())
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(temporary);
    }
    result
}

/// Hosts split large session syncs into pieces below this cap
/// (`native-code-host/src/transfer.rs`), so it bounds memory without limiting transcripts.
const MAX_RESPONSE_BYTES: u64 = 16 * 1024 * 1024;

fn valid_token(token: &str) -> bool {
    token.len() == 43
        && token
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// Trades a one-time pairing code for this desktop's own credential.
fn redeem(endpoint: &str, code: &str) -> Result<(String, String), String> {
    let result = post(
        endpoint,
        "/pair",
        None,
        &json!({"code":code}),
        REQUEST_TIMEOUT,
    )?;
    let token = result["token"]
        .as_str()
        .filter(|token| valid_token(token))
        .ok_or("Host returned an invalid device credential")?;
    let environment = result["environmentId"]
        .as_str()
        .filter(|id| !id.is_empty())
        .ok_or("Host identity is missing")?;
    Ok((token.into(), environment.into()))
}

const UNREACHABLE: &str = "Machine is unreachable.";
const NO_ANSWER: &str = "The host request did not complete. Retry to confirm its result.";

/// Whether a request failed on the way, so the machine may answer it later.
pub fn unreachable(error: &str) -> bool {
    error.starts_with(UNREACHABLE) || error == NO_ANSWER
}

const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
/// Git may talk to its own server, and listing models starts every agent.
const SLOW_REQUEST_TIMEOUT: Duration = Duration::from_secs(150);

fn request_timeout(method: &str) -> Duration {
    match method {
        "workspace.run" | "git.worktreeCreate" | "models.list" | "computer.status"
        | "computer.install" | "computer.ask" | "bridge.reply" => SLOW_REQUEST_TIMEOUT,
        // It waits for work, which may carry a file.
        "bridge.poll" => Duration::from_secs(90),
        _ => REQUEST_TIMEOUT,
    }
}

fn rpc(
    endpoint: &str,
    token: &str,
    environment_id: Option<&str>,
    method: &str,
    params: Value,
) -> Result<Value, String> {
    let payload = json!({ "version": 1, "environmentId": environment_id, "method": method, "params": params });
    post(
        endpoint,
        "/rpc",
        Some(token),
        &payload,
        request_timeout(method),
    )
}

fn post(
    endpoint: &str,
    route: &str,
    token: Option<&str>,
    payload: &Value,
    timeout: Duration,
) -> Result<Value, String> {
    let agent = ureq::AgentBuilder::new()
        .redirects(0)
        .timeout_connect(Duration::from_secs(5))
        .timeout(timeout)
        .build();
    let mut request = agent
        .post(&format!("{endpoint}{route}"))
        .set("Content-Type", "application/json");
    if let Some(token) = token {
        request = request.set("Authorization", &format!("Bearer {token}"));
    }
    let response = request.send_string(&payload.to_string());
    let response = match response {
        Ok(response) => response,
        Err(ureq::Error::Status(_, response)) => response,
        Err(ureq::Error::Transport(error)) if connection_refused(&error) => {
            return Err(format!(
                "{UNREACHABLE} Check the host and SSH tunnel, then reconnect."
            ))
        }
        Err(_) => return Err(NO_ANSWER.into()),
    };
    let status = response.status();
    let mut bytes = Vec::new();
    response
        .into_reader()
        .take(MAX_RESPONSE_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| NO_ANSWER)?;
    if bytes.len() as u64 > MAX_RESPONSE_BYTES {
        return Err("Host response is too large".into());
    }
    let value: Value = serde_json::from_slice(&bytes).map_err(|_| "Invalid host response")?;
    if let Some(error) = value.get("error").and_then(Value::as_str) {
        return Err(format!("Host rejected request: {error}"));
    }
    if status != 200 {
        return Err(format!("Host returned HTTP {status}"));
    }
    value
        .get("result")
        .cloned()
        .ok_or_else(|| "Invalid host response".into())
}

// Only a refused connection proves the local forwarding listener is gone.
// A slow request or an interrupted response says nothing about SSH health.
fn connection_refused(error: &ureq::Transport) -> bool {
    let mut source: Option<&(dyn std::error::Error + 'static)> = Some(error);
    while let Some(error) = source {
        if error
            .downcast_ref::<std::io::Error>()
            .is_some_and(|e| e.kind() == std::io::ErrorKind::ConnectionRefused)
        {
            return true;
        }
        source = error.source();
    }
    false
}

impl Connections {
    pub fn list(&self) -> Result<Vec<Machine>, String> {
        let _guard = self
            .store
            .lock()
            .map_err(|_| "Connection store is locked")?;
        Ok(read(&self.store_path())?
            .iter()
            .map(StoredMachine::public)
            .collect())
    }

    pub fn connect(&self, name: String, url: String, token: String) -> Result<Machine, String> {
        let endpoint = endpoint(&url)?;
        let token = match token.trim() {
            token if valid_token(token) => token.to_string(),
            code if code.chars().filter(char::is_ascii_alphanumeric).count() == 15 => {
                redeem(&endpoint, code)?.0
            }
            _ => {
                return Err(
                    "Enter the code that native-code-host pair prints on the machine".into(),
                )
            }
        };
        let descriptor = rpc(
            &endpoint,
            &token,
            None,
            "environment.describe",
            json!({"supportedProviders":protocol::supported_providers()}),
        )?;
        if descriptor.get("protocolVersion").and_then(Value::as_u64) != Some(1) {
            return Err("This host uses an incompatible protocol version".into());
        }
        let environment_id = descriptor
            .get("environmentId")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .ok_or("Host identity is missing")?
            .to_string();
        let name = if name.trim().is_empty() {
            descriptor
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("Remote machine")
                .to_string()
        } else {
            name.trim().chars().take(100).collect()
        };
        let _guard = self
            .store
            .lock()
            .map_err(|_| "Connection store is locked")?;
        let path = self.store_path();
        let mut machines = read(&path)?;
        let existing = machines.iter().find(|m| m.environment_id == environment_id);
        let id = existing
            .map(|m| m.id.clone())
            .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
        let machine = StoredMachine {
            id: id.clone(),
            name,
            endpoint,
            environment_id,
            token,
            ssh: existing.and_then(|m| m.ssh.clone()),
            paused: false,
            relay: existing.and_then(|m| m.relay.clone()),
            relay_online: existing.and_then(|m| m.relay_online),
            last_seen_at: existing.and_then(|m| m.last_seen_at.clone()),
        };
        machines.retain(|m| m.id != id);
        machines.push(machine.clone());
        write(&path, &machines)?;
        Ok(machine.public())
    }

    /// Stops talking to a machine, or starts again, without forgetting it.
    pub fn pause(&self, machine_id: &str, paused: bool) -> Result<(), String> {
        let _guard = self
            .store
            .lock()
            .map_err(|_| "Connection store is locked")?;
        let path = self.store_path();
        let mut machines = read(&path)?;
        let machine = machines
            .iter_mut()
            .find(|m| m.id == machine_id)
            .ok_or("Machine is no longer connected")?;
        machine.paused = paused;
        write(&path, &machines)?;
        if paused {
            self.tunnels.remove(machine_id);
            self.drop_relay_link(machine_id);
        }
        Ok(())
    }

    pub fn disconnect(&self, machine_id: &str) -> Result<(), String> {
        let _guard = self
            .store
            .lock()
            .map_err(|_| "Connection store is locked")?;
        let path = self.store_path();
        let mut machines = read(&path)?;
        machines.retain(|m| m.id != machine_id);
        write(&path, &machines)?;
        self.tunnels.remove(machine_id);
        self.drop_relay_link(machine_id);
        Ok(())
    }

    pub fn request(
        &self,
        machine_id: &str,
        method: &str,
        mut params: Value,
    ) -> Result<Value, String> {
        if method == "environment.describe" {
            let values = params
                .as_object_mut()
                .ok_or("Invalid host descriptor parameters")?;
            values
                .entry("supportedProviders")
                .or_insert_with(|| json!(protocol::supported_providers()));
        }
        if !supported_remote_method(method) {
            return Err("Unsupported remote operation".into());
        }
        let machine = {
            let _guard = self
                .store
                .lock()
                .map_err(|_| "Connection store is locked")?;
            read(&self.store_path())?
                .into_iter()
                .find(|m| m.id == machine_id)
                .ok_or("Machine is no longer connected")?
        };
        if machine.paused {
            return Err(format!(
                "{UNREACHABLE} You disconnected it. Connect it again in Settings → Connections."
            ));
        }
        if let Some(binding) = &machine.relay {
            let pending = machine.environment_id.is_empty();
            let result = self.relay_request(&machine, binding, method, &mut params)?;
            if !pending
                && method == "environment.describe"
                && result.get("environmentId").and_then(Value::as_str)
                    != Some(machine.environment_id.as_str())
            {
                return Err(
                    "Host identity changed. Add this machine again before continuing.".into(),
                );
            }
            return Ok(result);
        }
        let tunnel_lease = if let Some(target) = &machine.ssh {
            Some(
                self.tunnels
                    .endpoint(&machine.id, target)
                    .map_err(|error| format!("{UNREACHABLE} {error}"))?,
            )
        } else {
            None
        };
        let endpoint = tunnel_lease
            .as_ref()
            .map(|lease| lease.endpoint.as_str())
            .unwrap_or(&machine.endpoint);
        let response = rpc(
            endpoint,
            &machine.token,
            Some(&machine.environment_id),
            method,
            params,
        );
        if response
            .as_ref()
            .err()
            .is_some_and(|error| error.starts_with(UNREACHABLE))
        {
            if let Some(lease) = &tunnel_lease {
                self.tunnels.invalidate(&machine.id, lease);
            }
        }
        let result = response?;
        if method == "environment.describe"
            && result.get("environmentId").and_then(Value::as_str)
                != Some(machine.environment_id.as_str())
        {
            return Err("Host identity changed. Add this machine again before continuing.".into());
        }
        Ok(result)
    }
}

impl Connections {
    fn relay_link(
        &self,
        machine: &StoredMachine,
        binding: &relay::RelayBinding,
    ) -> Result<Arc<relay::RelayLink>, String> {
        // The map lock stays held across creation so two threads racing on the
        // same machine cannot both spawn a worker for it.
        let mut links = self.relay_links.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(link) = links.get(&machine.id) {
            return Ok(link.clone());
        }
        let auth = self
            .relay_auth
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
            .ok_or_else(|| {
                "Machine is unreachable. Sign in to Settings → Account to use the relay."
                    .to_string()
            })?;
        let timing = self
            .relay_timing
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let link = relay::RelayLink::start(
            auth.api_base(),
            binding.machine_id.clone(),
            binding.public_key.clone(),
            auth,
            timing,
        );
        links.insert(machine.id.clone(), link.clone());
        Ok(link)
    }

    fn drop_relay_link(&self, machine_id: &str) {
        if let Some(link) = self
            .relay_links
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(machine_id)
        {
            link.shutdown();
        }
    }

    fn relay_request(
        &self,
        machine: &StoredMachine,
        binding: &relay::RelayBinding,
        method: &str,
        params: &mut Value,
    ) -> Result<Value, String> {
        let pending = machine.environment_id.is_empty();
        if pending && method != "environment.describe" {
            return Err(
                "Machine is unreachable. Finish pairing it: run the relay enroll command on the machine and start the host with --relay."
                    .into(),
            );
        }
        let payload = json!({
            "version": 1,
            "environmentId": if pending { Value::Null } else { json!(machine.environment_id) },
            "method": method,
            "params": params,
        });
        let body = serde_json::to_vec(&payload).map_err(|_| "Invalid host request")?;
        let link = self.relay_link(machine, binding)?;
        let result = link.request(body, request_timeout(method));
        if result
            .as_ref()
            .err()
            .is_some_and(|error| error.starts_with(UNREACHABLE) || error == NO_ANSWER)
        {
            // Drop the link so a stale socket or a terminal close is reset on
            // the next attempt; the next call reconnects with a fresh hello.
            self.drop_relay_link(&machine.id);
        }
        let result = result?;
        if pending && method == "environment.describe" {
            if let Some(environment_id) = result
                .get("environmentId")
                .and_then(Value::as_str)
                .filter(|id| !id.is_empty())
                .map(str::to_owned)
            {
                self.resolve_relay_environment(&machine.id, &environment_id)?;
            }
        }
        Ok(result)
    }

    /// Records the host's environment id after the first successful relay
    /// `environment.describe`, so paths and identity checks use the real id.
    fn resolve_relay_environment(
        &self,
        local_id: &str,
        environment_id: &str,
    ) -> Result<(), String> {
        let _guard = self
            .store
            .lock()
            .map_err(|_| "Connection store is locked")?;
        let path = self.store_path();
        let mut machines = read(&path)?;
        let Some(index) = machines.iter().position(|m| m.id == local_id) else {
            return Ok(());
        };
        if machines[index].environment_id == environment_id {
            return Ok(());
        }
        if machines
            .iter()
            .any(|other| other.id != local_id && other.environment_id == environment_id)
        {
            return Err(
                "Another connection already uses this host identity. Remove the duplicate first."
                    .into(),
            );
        }
        machines[index].environment_id = environment_id.to_owned();
        write(&path, &machines)
    }

    fn relay_auth(&self) -> Result<Arc<dyn relay::RelayAuth>, String> {
        self.relay_auth
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
            .ok_or_else(|| "Sign in to Settings → Account to use the relay.".to_string())
    }

    /// Registers a new machine on the relay for a host public key. Returns the
    /// one-time machine token, which the caller shows to the user once.
    pub fn relay_register(
        &self,
        name: &str,
        platform: &str,
        arch: &str,
        host_version: &str,
        public_key: &str,
    ) -> Result<crate::cloud::EnrolledRelayMachine, String> {
        let name = name.trim();
        if name.is_empty() || name.chars().count() > 120 {
            return Err("Enter a name of up to 120 characters.".into());
        }
        let public_key =
            native_code_cloud_protocol::HostPublicKey::from_base64url(public_key.trim())
                .map_err(|_| "Enter the public key that native-code-host relay key printed.")?
                .to_base64url();
        let auth = self.relay_auth()?;
        auth.register_machine(&crate::cloud::RegisterRelayMachine {
            name,
            platform,
            arch,
            host_version,
            public_key: &public_key,
        })
    }

    /// Saves a relay-paired machine locally after registration and enrollment.
    /// The environment id is resolved from the host on first contact.
    pub fn relay_save(
        &self,
        machine_id: &str,
        name: &str,
        public_key: &str,
        environment_id: Option<&str>,
    ) -> Result<Machine, String> {
        let binding = relay::RelayBinding {
            machine_id: machine_id.trim().to_owned(),
            public_key: public_key.trim().to_owned(),
        };
        native_code_cloud_protocol::HostPublicKey::from_base64url(&binding.public_key)
            .map_err(|_| "The host public key is invalid.".to_string())?;
        let _guard = self
            .store
            .lock()
            .map_err(|_| "Connection store is locked")?;
        let path = self.store_path();
        let mut machines = read(&path)?;
        let existing = machines
            .iter()
            .find(|m| {
                m.relay
                    .as_ref()
                    .is_some_and(|r| r.machine_id == binding.machine_id)
            })
            .or_else(|| {
                environment_id
                    .filter(|id| !id.is_empty())
                    .and_then(|id| machines.iter().find(|m| m.environment_id == id))
            })
            .cloned();
        let id = existing
            .as_ref()
            .map(|m| m.id.clone())
            .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
        let machine = StoredMachine {
            id: id.clone(),
            name: name.trim().chars().take(100).collect(),
            endpoint: format!("relay://{}", binding.machine_id),
            environment_id: environment_id
                .map(str::to_owned)
                .filter(|id| !id.is_empty())
                .or_else(|| existing.as_ref().map(|m| m.environment_id.clone()))
                .unwrap_or_default(),
            token: String::new(),
            ssh: existing.as_ref().and_then(|m| m.ssh.clone()),
            paused: false,
            relay: Some(binding),
            relay_online: existing.as_ref().and_then(|m| m.relay_online),
            last_seen_at: existing.as_ref().and_then(|m| m.last_seen_at.clone()),
        };
        machines.retain(|m| m.id != id);
        machines.push(machine.clone());
        write(&path, &machines)?;
        Ok(machine.public())
    }

    /// Drops the cached relay connection for a local machine so the next
    /// request opens a fresh tunnel and handshake.
    pub fn relay_reset(&self, local_machine_id: &str) -> Result<(), String> {
        self.drop_relay_link(local_machine_id);
        Ok(())
    }

    /// Lists the account's machines as the relay reports them (online,
    /// last_seen_at, host_version).
    pub fn relay_machines(&self) -> Result<Vec<crate::cloud::RelayMachine>, String> {
        self.relay_auth()?.list_machines()
    }

    /// Refreshes online/last_seen for locally paired relay machines and drops
    /// machines the relay no longer lists. Returns whether anything changed.
    pub fn relay_sync_presence(&self) -> Result<bool, String> {
        let listed = self.relay_auth()?.list_machines()?;
        let guard = self
            .store
            .lock()
            .map_err(|_| "Connection store is locked")?;
        let path = self.store_path();
        let mut machines = read(&path)?;
        let before = machines
            .iter()
            .map(|m| {
                (
                    m.id.clone(),
                    m.relay_online,
                    m.last_seen_at.clone(),
                    m.environment_id.clone(),
                )
            })
            .collect::<Vec<_>>();
        for machine in &mut machines {
            let Some(binding) = &machine.relay else {
                continue;
            };
            match listed.iter().find(|row| row.id == binding.machine_id) {
                Some(row) => {
                    machine.relay_online = Some(row.online);
                    machine.last_seen_at = row.last_seen_at.clone();
                    if let Some(public_key) =
                        (!row.public_key.is_empty()).then_some(row.public_key.clone())
                    {
                        if let Some(relay) = machine.relay.as_mut() {
                            relay.public_key = public_key;
                        }
                    }
                }
                None => {
                    machine.relay_online = Some(false);
                }
            }
        }
        let after = machines
            .iter()
            .map(|m| {
                (
                    m.id.clone(),
                    m.relay_online,
                    m.last_seen_at.clone(),
                    m.environment_id.clone(),
                )
            })
            .collect::<Vec<_>>();
        let changed = before != after;
        if changed {
            write(&path, &machines)?;
        }
        drop(guard);
        Ok(changed)
    }

    /// Deletes a machine from the relay (`DELETE /v1/machines/{id}`), which
    /// revokes its token and closes host/desktop sockets with 4003. A local
    /// machine paired to it is removed as well.
    pub fn relay_delete(&self, relay_machine_id: &str) -> Result<(), String> {
        let auth = self.relay_auth()?;
        auth.delete_machine(relay_machine_id)?;
        let local = {
            let _guard = self
                .store
                .lock()
                .map_err(|_| "Connection store is locked")?;
            let path = self.store_path();
            let mut machines = read(&path)?;
            let found = machines
                .iter()
                .find(|m| {
                    m.relay
                        .as_ref()
                        .is_some_and(|binding| binding.machine_id == relay_machine_id)
                })
                .map(|m| m.id.clone());
            if let Some(id) = &found {
                machines.retain(|m| &m.id != id);
                write(&path, &machines)?;
            }
            found
        };
        if let Some(local) = local {
            self.drop_relay_link(&local);
        }
        Ok(())
    }
}

fn supported_remote_method(method: &str) -> bool {
    matches!(
        method,
        "environment.describe"
            | "projects.list"
            | "projects.browse"
            | "projects.open"
            | "models.list"
            | "sessions.list"
            | "sessions.update"
            | "sessions.delete"
            | "sessions.sync"
            | "sessions.syncChunk"
            | "commands.dispatch"
            | "attachments.upload"
            | "attachments.read"
            | "devices.revokeSelf"
            | "git.branches"
            | "git.switch"
            | "git.createBranch"
            | "git.worktrees"
            | "git.worktreeCreate"
            | "workspace.run"
            | "bridge.poll"
            | "bridge.reply"
            | "bots.open"
            | "policy.set"
            | "audit.list"
            | "computer.status"
            | "computer.install"
            | "computer.ask"
    )
}

impl Connections {
    fn start_ssh_job(
        self: &Arc<Self>,
        target: SshTarget,
        name: String,
        existing: Option<StoredMachine>,
        upgrade: bool,
    ) -> Result<String, String> {
        let job = Job::new();
        let id = job.view().id;
        {
            let mut jobs = self
                .jobs
                .lock()
                .map_err(|_| "Connection setup is unavailable")?;
            if jobs.values().any(|job| !job.view().done) {
                return Err(
                    "Another SSH connection is being set up. Finish or cancel it first.".into(),
                );
            }
            jobs.retain(|_, job| !job.view().done);
            jobs.insert(id.clone(), job.clone());
        }
        let state = self.clone();
        std::thread::spawn(move || {
            let prepared = (|| -> Result<(StoredMachine, Tunnel), String> {
                let askpass = job.askpass()?;
                let mut target = target;
                let package = |job: &Arc<Job>| -> Result<Option<ssh::Package>, String> {
                    let Some(directory) = ssh::Package::directory() else {
                        return Ok(None);
                    };
                    let uname = ssh::run_script(&target, "uname -sm\n".into(), job, &askpass)?;
                    ssh::Package::choose(&directory, &uname).map(Some)
                };
                let mut code = None;
                if existing.is_none() || upgrade {
                    ssh::probe(&target, &job, &askpass)?;
                    let package = package(&job)?;
                    let script = if upgrade {
                        job.message("Updating Native Code Host on the machine…");
                        ssh::upgrade_script(package.as_ref(), target.remote_port)?
                    } else {
                        job.message("Installing or starting Native Code Host…");
                        ssh::bootstrap_script(package.as_ref())?
                            + &ssh::pairing_script(&ssh::device_name())
                    };
                    let output = ssh::run_script(&target, script, &job, &askpass)?;
                    let mut lines = output.lines().rev();
                    let mut reported = || -> Result<Value, String> {
                        serde_json::from_str(lines.next().unwrap_or_default())
                            .map_err(|_| "Host setup returned an invalid response".into())
                    };
                    if !upgrade {
                        code = reported()?["code"].as_str().map(str::to_owned);
                        if code.is_none() {
                            return Err("Host pairing returned an invalid response".into());
                        }
                    }
                    target.remote_port = reported()?["port"]
                        .as_u64()
                        .and_then(|port| u16::try_from(port).ok())
                        .filter(|port| *port > 0)
                        .ok_or("Host did not report a valid port")?;
                } else {
                    job.message("Reconnecting to the machine…");
                }
                job.message("Opening the secure connection…");
                let tunnel = Tunnel::start(&target, Some(&job), Some(&askpass))?;
                let mut machine = match existing {
                    Some(existing) => StoredMachine {
                        ssh: Some(target.clone()),
                        paused: false,
                        ..existing
                    },
                    None => {
                        job.message("Pairing this desktop with the host…");
                        let (token, environment_id) = redeem(
                            &format!("http://127.0.0.1:{}", tunnel.port),
                            &code.unwrap_or_default(),
                        )?;
                        StoredMachine {
                            id: uuid::Uuid::new_v4().to_string(),
                            name,
                            endpoint: format!("ssh://{}", target.target),
                            environment_id,
                            token,
                            ssh: Some(target.clone()),
                            paused: false,
                            relay: None,
                            relay_online: None,
                            last_seen_at: None,
                        }
                    }
                };
                let descriptor = rpc(
                    &format!("http://127.0.0.1:{}", tunnel.port),
                    &machine.token,
                    Some(&machine.environment_id),
                    "environment.describe",
                    json!({"supportedProviders":protocol::supported_providers()}),
                )?;
                if descriptor.get("protocolVersion").and_then(Value::as_u64) != Some(1) {
                    return Err("This host uses an incompatible protocol version".into());
                }
                if descriptor.get("environmentId").and_then(Value::as_str)
                    != Some(&machine.environment_id)
                {
                    return Err(
                        "Host identity changed. Remove this connection and add the machine again."
                            .into(),
                    );
                }
                if upgrade && descriptor["hostVersion"] != env!("CARGO_PKG_VERSION") {
                    return Err("The host did not update. Try again, or check its log.".into());
                }
                if machine.name.trim().is_empty() {
                    machine.name = descriptor
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or(&target.target)
                        .chars()
                        .take(100)
                        .collect();
                }
                Ok((machine, tunnel))
            })();
            job.complete(|| {
                let (mut machine, tunnel) = prepared?;
                let _guard = state
                    .store
                    .lock()
                    .map_err(|_| "Connection store is locked")?;
                let path = state.store_path();
                let mut machines = read(&path)?;
                if let Some(old) = machines
                    .iter()
                    .find(|m| m.environment_id == machine.environment_id)
                {
                    machine.id = old.id.clone();
                }
                machines.retain(|m| m.id != machine.id);
                machines.push(machine.clone());
                write(&path, &machines)?;
                state.tunnels.insert(machine.id.clone(), tunnel);
                Ok(machine.public())
            });
        });
        Ok(id)
    }

    pub fn ssh_begin(
        self: &Arc<Self>,
        target: String,
        name: String,
        port: Option<u16>,
        identity: &str,
    ) -> Result<String, String> {
        let target = ssh::validate_target(&target, port)?;
        let identity = ssh::validate_identity(identity)?;
        self.start_ssh_job(
            SshTarget {
                target,
                port,
                remote_port: 3774,
                identity,
            },
            name.trim().chars().take(100).collect(),
            None,
            false,
        )
    }

    pub fn ssh_reconnect(
        self: &Arc<Self>,
        machine_id: &str,
        upgrade: bool,
    ) -> Result<String, String> {
        let machine = {
            let _guard = self
                .store
                .lock()
                .map_err(|_| "Connection store is locked")?;
            read(&self.store_path())?
                .into_iter()
                .find(|m| m.id == machine_id)
                .ok_or("Machine is no longer connected")?
        };
        let target = machine
            .ssh
            .clone()
            .ok_or("This connection does not use SSH")?;
        self.start_ssh_job(target, machine.name.clone(), Some(machine), upgrade)
    }

    pub fn ssh_poll(&self, job_id: &str) -> Result<JobView, String> {
        Ok(self.job(job_id)?.view())
    }

    pub fn ssh_answer(&self, job_id: &str, prompt_id: &str, answer: String) -> Result<(), String> {
        self.job(job_id)?.answer(prompt_id, answer)
    }

    pub fn ssh_cancel(&self, job_id: &str) -> Result<(), String> {
        self.job(job_id)?.cancel();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    struct ReceivedRequest {
        headers: String,
        payload: Value,
    }

    fn host_fixture(
        responses: Vec<Value>,
    ) -> (
        String,
        std::sync::mpsc::Receiver<ReceivedRequest>,
        std::thread::JoinHandle<()>,
    ) {
        use std::io::{BufRead, BufReader};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let endpoint = format!("http://{}", listener.local_addr().unwrap());
        let (sender, receiver) = std::sync::mpsc::channel();
        let server = std::thread::spawn(move || {
            for response in responses {
                let (mut stream, _) = listener.accept().unwrap();
                stream
                    .set_read_timeout(Some(std::time::Duration::from_secs(3)))
                    .unwrap();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut headers = String::new();
                let mut length = 0;
                loop {
                    let mut line = String::new();
                    reader.read_line(&mut line).unwrap();
                    if line == "\r\n" {
                        break;
                    }
                    if let Some((key, value)) = line.split_once(':') {
                        if key.eq_ignore_ascii_case("content-length") {
                            length = value.trim().parse().unwrap();
                        }
                    }
                    headers.push_str(&line);
                }
                let mut body = vec![0; length];
                reader.read_exact(&mut body).unwrap();
                let _ = sender.send(ReceivedRequest {
                    headers,
                    payload: serde_json::from_slice(&body).unwrap(),
                });
                let body = response.to_string();
                write!(stream, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nContent-Type: application/json\r\nConnection: close\r\n\r\n{}", body.len(), body).unwrap();
            }
        });
        (endpoint, receiver, server)
    }

    #[test]
    fn existing_store_remains_compatible_and_credentials_are_private() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("remote-machines.json");
        std::fs::write(&path, r#"[{"id":"old","name":"server","endpoint":"https://host.example","environmentId":"env","token":"private"}]"#).unwrap();
        let connections = Connections::new(dir.path());
        let machine = connections.machine_for_environment("env").unwrap();
        assert_eq!(machine.id, "old");
        assert_eq!(machine.ssh, None);
        assert!(!serde_json::to_string(&machine).unwrap().contains("private"));
        assert!(!format!("{connections:?}").contains("private"));
        connections.disconnect("old").unwrap();
        assert!(connections.list().unwrap().is_empty());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "[]");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                std::fs::metadata(path).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
    }

    #[test]
    fn connecting_same_host_keeps_identity_and_scopes_authenticated_requests() {
        let descriptor =
            json!({ "result": { "protocolVersion": 1, "environmentId": "env", "name": "Server" }});
        let (url, requests, server) = host_fixture(vec![
            descriptor.clone(),
            descriptor,
            json!({ "result": { "projects": [] } }),
            json!({ "result": { "protocolVersion": 1, "environmentId": "replacement" } }),
        ]);
        let dir = tempfile::tempdir().unwrap();
        let connections = Connections::new(dir.path());
        let token = "a".repeat(43);
        let first = connections
            .connect("".into(), url.clone(), token.clone())
            .unwrap();
        assert_eq!(first.name, "Server");
        let second = connections
            .connect(" New name ".into(), url, token.clone())
            .unwrap();
        assert_eq!(first.id, second.id);
        assert_eq!(second.name, "New name");
        assert_eq!(connections.list().unwrap().len(), 1);
        assert_eq!(
            connections
                .request(&first.id, "projects.list", json!({}))
                .unwrap(),
            json!({ "projects": [] })
        );
        let error = connections
            .request(&first.id, "environment.describe", json!({}))
            .unwrap_err();
        assert!(error.starts_with("Host identity changed"));
        server.join().unwrap();
        let requests: Vec<_> = requests.iter().collect();
        assert_eq!(requests.len(), 4);
        for request in &requests {
            assert!(request.headers.starts_with("POST /rpc HTTP/1.1"));
            assert!(request
                .headers
                .contains(&format!("Authorization: Bearer {token}")));
            assert_eq!(request.payload["version"], 1);
        }
        assert_eq!(requests[0].payload["environmentId"], Value::Null);
        assert_eq!(requests[2].payload["environmentId"], "env");
        assert_eq!(requests[2].payload["method"], "projects.list");
        assert!(requests[3].payload["params"]["supportedProviders"]
            .as_array()
            .unwrap()
            .contains(&json!("devin")));
    }

    #[test]
    fn a_paused_machine_is_never_contacted_until_it_is_resumed() {
        let descriptor =
            json!({ "result": { "protocolVersion": 1, "environmentId": "env", "name": "Server" }});
        let (url, requests, server) = host_fixture(vec![descriptor.clone(), descriptor]);
        let dir = tempfile::tempdir().unwrap();
        let connections = Connections::new(dir.path());
        let id = connections
            .connect(String::new(), url, "a".repeat(43))
            .unwrap()
            .id;
        requests.recv().unwrap();

        connections.pause(&id, true).unwrap();
        let error = connections
            .request(&id, "environment.describe", json!({}))
            .unwrap_err();
        assert!(unreachable(&error), "{error}");
        assert!(requests.try_recv().is_err());
        assert!(Connections::new(dir.path()).list().unwrap()[0].paused);

        connections.pause(&id, false).unwrap();
        connections
            .request(&id, "environment.describe", json!({}))
            .unwrap();
        requests.recv().unwrap();
        assert!(!connections.list().unwrap()[0].paused);
        assert!(connections.pause("gone", true).is_err());
        server.join().unwrap();
    }

    #[test]
    fn incompatible_pairing_does_not_create_a_machine() {
        let (url, _, server) = host_fixture(vec![
            json!({ "result": { "protocolVersion": 2, "environmentId": "env" } }),
        ]);
        let dir = tempfile::tempdir().unwrap();
        let connections = Connections::new(dir.path());
        assert!(connections
            .connect("".into(), url, "a".repeat(43))
            .unwrap_err()
            .contains("incompatible"));
        server.join().unwrap();
        assert!(connections.list().unwrap().is_empty());
        assert!(!dir.path().join("remote-machines.json").exists());
    }

    #[test]
    fn invalid_store_and_unknown_remote_operations_never_fall_back() {
        let dir = tempfile::tempdir().unwrap();
        let connections = Connections::new(dir.path());
        assert_eq!(
            connections
                .request("missing", "git.arbitrary", json!({}))
                .unwrap_err(),
            "Unsupported remote operation"
        );
        assert_eq!(
            connections
                .request(
                    "missing",
                    "workspace.run",
                    json!({ "path": "/tmp/private" })
                )
                .unwrap_err(),
            "Machine is no longer connected"
        );
        std::fs::write(connections.store_path(), "invalid").unwrap();
        assert!(connections.list().is_err());
        assert!(connections.disconnect("missing").is_err());
        assert_eq!(
            std::fs::read_to_string(connections.store_path()).unwrap(),
            "invalid"
        );
    }

    #[test]
    fn remote_paths_round_trip_unix_drives_and_unc_roots() {
        for (host, normalized, qualified) in [
            (
                "/home/user/repo",
                "/home/user/repo",
                "remote://env/home/user/repo",
            ),
            (
                r"C:\Users\Nick\repo",
                "C:/Users/Nick/repo",
                "remote://env/C:/Users/Nick/repo",
            ),
            (
                r"\\server\share\repo",
                "//server/share/repo",
                "remote://env//server/share/repo",
            ),
            ("/", "/", "remote://env/"),
            ("C:", "C:", "remote://env/C:"),
        ] {
            assert_eq!(remote_path("env", host), qualified);
            let parsed = parse_remote_path(qualified).unwrap();
            assert_eq!(parsed.environment_id, "env");
            assert_eq!(parsed.host_path, normalized);
        }
        assert!(parse_remote_path("/local/repo").is_none());
        assert!(parse_remote_path("remote://env").is_none());
        assert!(parse_remote_path("remote:///repo").is_none());
    }

    #[test]
    fn a_slow_host_does_not_look_like_a_dead_tunnel() {
        use std::{net::TcpListener, thread, time::Duration};
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let server = thread::spawn(move || {
            let (_stream, _) = listener.accept().unwrap();
            thread::sleep(Duration::from_millis(200));
        });
        let error = ureq::get(&url)
            .timeout(Duration::from_millis(50))
            .call()
            .unwrap_err();
        let ureq::Error::Transport(error) = error else {
            panic!("Expected a timeout")
        };
        assert!(!connection_refused(&error));
        server.join().unwrap();
        // A freed ephemeral port can be claimed by another parallel fixture.
        // Exercise ureq's actual wrapped I/O source without that port race.
        let error = ureq::Error::from(std::io::Error::from(std::io::ErrorKind::ConnectionRefused));
        let ureq::Error::Transport(error) = error else {
            panic!("Expected a refused connection")
        };
        assert!(connection_refused(&error));
    }

    #[test]
    fn desktop_forwards_supported_host_operations() {
        for method in [
            "git.branches",
            "git.switch",
            "git.createBranch",
            "git.worktrees",
            "git.worktreeCreate",
            "attachments.upload",
            "attachments.read",
        ] {
            assert!(supported_remote_method(method), "{method}");
        }
        assert!(!supported_remote_method("git.arbitrary"));
    }
    #[test]
    fn endpoints_require_an_encrypted_route_and_no_embedded_secrets() {
        assert_eq!(
            endpoint("http://127.0.0.1:3774/").unwrap(),
            "http://127.0.0.1:3774"
        );
        assert!(endpoint("http://[::1]:3774").is_ok());
        assert!(endpoint("https://host.example").is_ok());
        for url in [
            "http://192.168.1.5:3774",
            "file:///tmp/socket",
            "https://user:secret@host.example",
            "https://host.example/rpc",
            "https://host.example?token=secret",
            "https://host.example#secret",
        ] {
            assert!(endpoint(url).is_err(), "{url}");
        }
    }
    #[test]
    fn public_machine_metadata_never_contains_the_token() {
        let stored = StoredMachine {
            id: "id".into(),
            name: "server".into(),
            endpoint: "https://host.example".into(),
            environment_id: "env".into(),
            token: "secret".into(),
            ssh: None,
            paused: false,
            relay: None,
            relay_online: None,
            last_seen_at: None,
        };
        let value = serde_json::to_string(&stored.public()).unwrap();
        assert!(!value.contains("secret"));
        assert!(!value.contains("token"));
    }
}
