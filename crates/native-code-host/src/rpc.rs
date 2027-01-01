//! The methods a paired desktop may call.
use crate::{
    attachments, command, engine::Engine, policy::Policy, transfer::Transfers, turn, workspace,
};
use native_code_core::{catalog, provider::Kind};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{Arc, Mutex},
    time::{Duration, Instant, SystemTime},
};

pub const PROTOCOL: u64 = 1;
const MODELS_FOR: Duration = Duration::from_secs(300);
const PROVIDERS_FOR: Duration = Duration::from_secs(30);

/// What this host can do beyond the first protocol, so that a newer desktop
/// can tell an outdated host from a broken one.
pub const CAPABILITIES: &[&str] = &[
    "sessions.steer",
    "sessions.draft",
    "sessions.plan",
    "attachments.upload",
    "workspace.run",
    "git.worktreeCreate",
    "bridge",
    "bridge.tools",
    "bots",
    "policy",
];

type Listing = (Instant, PathBuf, Option<SystemTime>, Value);

pub struct Rpc {
    pub engine: Arc<Engine>,
    transfers: Arc<Transfers>,
    models: Arc<Mutex<HashMap<String, Listing>>>,
    providers: Arc<Mutex<Option<(Instant, Vec<Kind>)>>>,
}

impl Clone for Rpc {
    fn clone(&self) -> Self {
        Self {
            engine: self.engine.clone(),
            transfers: self.transfers.clone(),
            models: self.models.clone(),
            providers: self.providers.clone(),
        }
    }
}

impl Rpc {
    pub fn new(engine: Arc<Engine>) -> Self {
        Self {
            engine,
            transfers: Arc::new(Transfers::default()),
            models: Arc::default(),
            providers: Arc::default(),
        }
    }

    /// Looking for agents walks the PATH, so the answer is kept briefly.
    fn providers(&self) -> Vec<Kind> {
        let mut held = self.providers.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((at, kinds)) = held.as_ref()
            && at.elapsed() < PROVIDERS_FOR
        {
            return kinds.clone();
        }
        let kinds: Vec<Kind> = Kind::ALL
            .iter()
            .copied()
            .filter(|kind| self.engine.agents.resolve(*kind).is_some())
            .collect();
        *held = Some((Instant::now(), kinds.clone()));
        kinds
    }

    fn describe(&self, params: &Value) -> Result<Value, String> {
        let supported = params["supportedProviders"].as_array();
        let providers: Vec<&str> = self
            .providers()
            .into_iter()
            .map(Kind::id)
            .filter(|id| supported.is_none_or(|ids| ids.iter().any(|known| known == id)))
            .collect();
        let store = self.engine.store();
        Ok(json!({
            "protocolVersion": PROTOCOL,
            "environmentId": store.environment_id,
            "name": crate::machine::name(),
            "platform": std::env::consts::OS,
            "arch": std::env::consts::ARCH,
            "osVersion": crate::machine::os_version(),
            "hostVersion": env!("CARGO_PKG_VERSION"),
            "providers": providers,
            "capabilities": CAPABILITIES,
            "policy": Policy::load(&store)?,
            "notice": crate::service::notice(),
        }))
    }

    fn models(&self) -> Result<Value, String> {
        let (mut models, mut errors) = (json!({}), json!({}));
        let listed: Vec<_> = std::thread::scope(|scope| {
            self.providers()
                .into_iter()
                .map(|kind| (kind, scope.spawn(move || self.models_of(kind))))
                .collect::<Vec<_>>()
                .into_iter()
                .map(|(kind, listing)| (kind, listing.join()))
                .collect()
        });
        for (kind, listing) in listed {
            match listing {
                Ok(Ok(rows)) => models[kind.id()] = rows,
                Ok(Err(error)) => errors[kind.id()] = error.into(),
                Err(_) => errors[kind.id()] = "Could not list models".into(),
            }
        }
        Ok(json!({"models":models,"errors":errors}))
    }

    fn models_of(&self, kind: Kind) -> Result<Value, String> {
        let binary = self.engine.agents.resolve(kind).ok_or("Not installed")?;
        let modified = std::fs::metadata(&binary)
            .and_then(|meta| meta.modified())
            .ok();
        let held = |models: &HashMap<String, Listing>| {
            models
                .get(kind.id())
                .filter(|(at, path, stamp, _)| {
                    at.elapsed() < MODELS_FOR && *path == binary && *stamp == modified
                })
                .map(|(.., rows)| rows.clone())
        };
        if let Some(rows) = held(&self.models.lock().unwrap_or_else(|e| e.into_inner())) {
            return Ok(rows);
        }
        let rows = catalog::wire_models(kind, &self.engine.agents.models(kind)?);
        self.models
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(
                kind.id().into(),
                (Instant::now(), binary, modified, rows.clone()),
            );
        Ok(rows)
    }

    fn sessions(&self, params: &Value) -> Result<Value, String> {
        let project = command::text(&params["projectId"], "project ID", 128)?;
        let store = self.engine.store();
        store.project(project)?;
        Ok(store
            .sessions(Some(project))?
            .iter()
            .map(|session| {
                let mut row = session.summary();
                row["worktreeCwd"] = json!(session.session.worktree_cwd);
                row
            })
            .collect::<Vec<_>>()
            .into())
    }

    pub fn call(&self, device: &str, method: &str, params: &Value) -> Result<Value, String> {
        let engine = &self.engine;
        let id = |key: &str| command::text(&params[key], key, 128);
        match method {
            "environment.describe" => self.describe(params),
            "projects.list" => Ok(json!(engine.store().projects()?)),
            "projects.browse" => workspace::browse(params),
            "projects.open" => Ok(json!(engine.open_project(command::text(
                &params["cwd"],
                "path",
                4096
            )?)?)),
            "models.list" => self.models(),
            "sessions.list" => self.sessions(params),
            "sessions.update" => engine.update_session(params),
            "sessions.delete" => engine.delete_session(params),
            "sessions.sync" => {
                let session = id("sessionId")?;
                let value = engine.store().sync(session, params["revision"].as_u64())?;
                Ok(self.transfers.offer(device, session, value))
            }
            "sessions.syncChunk" => self.transfers.chunk(device, params),
            "commands.dispatch" => Ok(json!(engine.command(device, params)?)),
            "attachments.upload" => attachments::upload(&engine.home.attachments(), params),
            "attachments.read" => {
                let blocks = engine.store().blocks(id("sessionId")?)?;
                attachments::read(&engine.home.attachments(), &blocks, params)
            }
            "git.worktrees" => workspace::worktrees(engine, params),
            "git.worktreeCreate" => workspace::create_worktree(engine, params),
            "git.branches" => workspace::branches(engine, params),
            "git.switch" => workspace::switch_branch(engine, params),
            "git.createBranch" => workspace::create_branch(engine, params),
            "workspace.run" => workspace::run(engine, params),
            "bridge.poll" => {
                let active = turn::call_ids(&params["active"]);
                Ok(json!({
                    "calls": engine.proxy.poll(device, id("client")?, &active),
                }))
            }
            "bridge.reply" => {
                let result = if params["ok"] == true {
                    Ok(params["result"].clone())
                } else {
                    Err(params["error"]
                        .as_str()
                        .unwrap_or("The desktop could not complete this")
                        .to_owned())
                };
                Ok(json!({"accepted": engine.proxy.reply(device, id("callId")?, result)}))
            }
            "bots.open" => Ok(json!(engine.open_bot(
                &command::bot_id(&params["botId"])?,
                params["name"].as_str().unwrap_or_default(),
            )?)),
            "policy.set" => {
                let policy: Policy = serde_json::from_value(params["policy"].clone())
                    .map_err(|_| "Invalid machine permissions")?;
                policy.save(&engine.store(), device)?;
                Ok(json!(policy))
            }
            "audit.list" => {
                Ok(json!(engine.store().audited(
                    params["limit"].as_u64().unwrap_or(200).min(1_000) as u32
                )?))
            }
            "computer.status" => crate::machine::computer_status(engine),
            "computer.install" => crate::machine::install_computer(engine),
            "computer.ask" => crate::machine::ask_for_privacy(engine),
            "devices.revokeSelf" => {
                let store = engine.store();
                store.audit("revoke", &json!({"device":device}))?;
                let revoked = store.revoke_device(device)?;
                drop(store);
                engine.proxy.end(|_, owner| owner == device);
                Ok(json!({"revoked":revoked}))
            }
            _ => Err("Unsupported host method".into()),
        }
    }
}
