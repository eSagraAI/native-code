//! The host's only door: loopback HTTP, reached through the desktop's own SSH
//! tunnel, and a device token on every call but redeeming a pairing code.
use crate::rpc::{PROTOCOL, Rpc};
use serde_json::{Value, json};
use std::{
    io::Read,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};
use tiny_http::{Header, Method, Request, Response, Server};

const MAX_BODY: u64 = 16 * 1024 * 1024;
const MAX_REQUESTS: usize = 96;
const MAX_FAILURES: u32 = 5;
const LOCKOUT: Duration = Duration::from_secs(30);

pub struct Http {
    server: Arc<Server>,
    rpc: Rpc,
    running: AtomicUsize,
    /// Wrong pairing codes since the last right one.
    failures: Mutex<(u32, Option<Instant>)>,
}

pub type Reply = (u16, Value);

fn refuse(status: u16, error: &str) -> Reply {
    (status, json!({"error":error}))
}

fn header<'a>(request: &'a Request, name: &'static str) -> Option<&'a str> {
    request
        .headers()
        .iter()
        .find(|header| header.field.equiv(name))
        .map(|header| header.value.as_str())
}

fn body(request: &mut Request) -> Result<Value, Reply> {
    let mut bytes = Vec::new();
    request
        .as_reader()
        .take(MAX_BODY + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| refuse(400, "The request did not arrive complete"))?;
    if bytes.len() as u64 > MAX_BODY {
        return Err(refuse(413, "Request is too large"));
    }
    serde_json::from_slice(&bytes).map_err(|_| refuse(400, "Invalid request"))
}

impl Http {
    pub fn bind(rpc: Rpc, port: u16) -> Result<Arc<Self>, String> {
        let server = Server::http(("127.0.0.1", port))
            .map_err(|error| format!("Cannot listen on 127.0.0.1:{port}: {error}"))?;
        Ok(Arc::new(Self {
            server: Arc::new(server),
            rpc,
            running: AtomicUsize::new(0),
            failures: Mutex::default(),
        }))
    }

    pub fn port(&self) -> u16 {
        self.server
            .server_addr()
            .to_ip()
            .map_or(0, |address| address.port())
    }

    pub fn stop(&self) {
        self.server.unblock();
    }

    /// Serves until [`Http::stop`].
    pub fn serve(self: &Arc<Self>) {
        while let Ok(request) = self.server.recv() {
            if self.running.fetch_add(1, Ordering::AcqRel) >= MAX_REQUESTS {
                self.running.fetch_sub(1, Ordering::AcqRel);
                respond(request, refuse(503, "The host is busy"));
                continue;
            }
            let http = self.clone();
            let spawned = std::thread::Builder::new()
                .name("nc-host-rpc".into())
                .spawn(move || {
                    http.answer(request);
                    http.running.fetch_sub(1, Ordering::AcqRel);
                });
            if spawned.is_err() {
                self.running.fetch_sub(1, Ordering::AcqRel);
            }
        }
    }

    fn answer(&self, mut request: Request) {
        let reply = self.route(&mut request).unwrap_or_else(|refused| refused);
        respond(request, reply);
    }

    fn route(&self, request: &mut Request) -> Result<Reply, Reply> {
        // Browsers always say where a page comes from; no page may talk to us.
        if header(request, "Origin").is_some() || *request.method() != Method::Post {
            return Err(refuse(403, "Unsupported request origin or route"));
        }
        match request.url() {
            "/pair" => self.pair(&body(request)?),
            "/rpc" => self.rpc(request),
            _ => Err(refuse(403, "Unsupported request origin or route")),
        }
    }

    fn pair(&self, body: &Value) -> Result<Reply, Reply> {
        let mut failures = self.failures.lock().unwrap_or_else(|e| e.into_inner());
        if failures.1.is_some_and(|until| until > Instant::now()) {
            return Err(refuse(
                429,
                "Too many wrong pairing codes. Wait half a minute and try again.",
            ));
        }
        let store = self.rpc.engine.store();
        match store.redeem_pairing(body["code"].as_str().unwrap_or_default()) {
            Ok((device, token)) => {
                *failures = (0, None);
                let _ = store.audit("pair", &json!({"device":device}));
                Ok((
                    200,
                    json!({"result":{"token":token,"environmentId":store.environment_id}}),
                ))
            }
            Err(error) => {
                failures.0 += 1;
                if failures.0 >= MAX_FAILURES {
                    *failures = (0, Some(Instant::now() + LOCKOUT));
                    let _ = store.audit("pair.locked", &json!({}));
                }
                Err(refuse(400, &error))
            }
        }
    }

    fn device(&self, token: Option<&str>) -> Result<String, Reply> {
        token
            .and_then(|token| self.rpc.engine.store().device(token).ok().flatten())
            .ok_or_else(|| refuse(401, "Device credential is invalid or revoked"))
    }

    fn rpc(&self, request: &mut Request) -> Result<Reply, Reply> {
        let token = header(request, "Authorization")
            .and_then(|value| value.strip_prefix("Bearer "))
            .map(str::to_owned);
        self.device(token.as_deref())?;
        let body = body(request)?;
        // The device may have been revoked while a large body was arriving.
        let device = self.device(token.as_deref())?;
        Ok(handle_rpc(&self.rpc, &device, &body))
    }
}

/// Validates and dispatches one JSON RPC body for an authenticated device.
/// Shared by the loopback HTTP server and the relay tunnel so both enforce the
/// same protocol version and host identity checks.
pub fn handle_rpc(rpc: &Rpc, device: &str, body: &Value) -> Reply {
    if body["version"] != PROTOCOL {
        return refuse(400, "Incompatible protocol version");
    }
    let method = body["method"].as_str().unwrap_or_default();
    if method != "environment.describe"
        && body["environmentId"] != rpc.engine.store().environment_id.as_str()
    {
        return refuse(
            400,
            "Host identity changed; reconnect this machine explicitly",
        );
    }
    match rpc.call(device, method, &body["params"]) {
        Ok(result) => (200, json!({"result":result})),
        Err(error) => refuse(400, &error),
    }
}

fn respond(request: Request, (status, body): Reply) {
    let mut response = Response::from_string(body.to_string()).with_status_code(status);
    for (name, value) in [
        ("Content-Type", "application/json"),
        ("Cache-Control", "no-store"),
        ("X-Content-Type-Options", "nosniff"),
    ] {
        response.add_header(Header::from_bytes(name, value).expect("static header"));
    }
    let _ = request.respond(response);
}
