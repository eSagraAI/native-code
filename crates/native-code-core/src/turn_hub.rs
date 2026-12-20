//! Hub de proceso para los bridges de capacidad por turno (browser, computer,
//! sandbox, vault, email): un único listener loopback estable por proceso y
//! credenciales estables por sesión, con puerta de turno activo.
//!
//! Es el patrón que ya usa `visual_bridge`. Antes cada `Server::start` bindeaba
//! un puerto efímero y generaba un secreto nuevo: el entorno inyectado al
//! proveedor cambiaba en cada turno, lo que rompía la clave del pool parked (el
//! proceso proveedor nunca se reutilizaba en caliente) y dejaba la config MCP
//! de un proceso reutilizado apuntando a un puerto muerto. Con el hub, el
//! endpoint y el token son estables entre turnos de la misma sesión y la puerta
//! de turno (`active`) preserva el mismo límite de seguridad: sin turno activo
//! no se sirve ninguna llamada.
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    net::{TcpListener, TcpStream},
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc, Mutex, OnceLock,
    },
    thread,
};

/// El handler de herramientas que cada bridge ejecuta por llamada.
pub(crate) type Handler = Arc<dyn Fn(&str, &Value) -> Result<String, String> + Send + Sync>;

/// Credenciales y estado de turno de una sesión en el hub.
pub(crate) struct SessionCapability {
    /// Secreto estable de la sesión: se genera una vez y no rota por turno.
    secret: String,
    generation: u64,
    active: bool,
    handler: Handler,
}

pub(crate) struct TurnHub {
    endpoint: String,
    sessions: Mutex<HashMap<i64, SessionCapability>>,
    max_connections: usize,
}

impl TurnHub {
    /// Obtiene (o crea una vez) el hub del bridge. `slot` es la static del
    /// bridge; `on_connection` despacha cada conexión aceptada.
    pub(crate) fn get(
        slot: &'static OnceLock<Mutex<Option<Arc<TurnHub>>>>,
        name: &str,
        max_connections: usize,
        on_connection: fn(TcpStream, &Arc<TurnHub>),
    ) -> Result<Arc<TurnHub>, String> {
        let mut guard = slot
            .get_or_init(Default::default)
            .lock()
            .map_err(|_| format!("{name} bridge hub unavailable"))?;
        if let Some(hub) = &*guard {
            return Ok(hub.clone());
        }
        let listener = TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
        let endpoint = listener
            .local_addr()
            .map_err(|e| e.to_string())?
            .to_string();
        let hub = Arc::new(TurnHub {
            endpoint,
            sessions: Mutex::new(HashMap::new()),
            max_connections,
        });
        let owner = hub.clone();
        let connections = Arc::new(AtomicUsize::new(0));
        let hub_thread = format!("nc-{name}-hub");
        let call_thread = format!("nc-{name}-call");
        thread::Builder::new()
            .name(hub_thread)
            .spawn(move || {
                for stream in listener.incoming() {
                    let Ok(stream) = stream else { break };
                    if connections.fetch_add(1, Ordering::Relaxed) >= owner.max_connections {
                        connections.fetch_sub(1, Ordering::Relaxed);
                        continue;
                    }
                    let owner = owner.clone();
                    let connections = connections.clone();
                    let call_thread = call_thread.clone();
                    let _ = thread::Builder::new().name(call_thread).spawn(move || {
                        on_connection(stream, &owner);
                        connections.fetch_sub(1, Ordering::Relaxed);
                    });
                }
            })
            .map_err(|e| format!("Cannot start the {name} bridge hub: {e}"))?;
        *guard = Some(hub.clone());
        Ok(hub)
    }

    pub(crate) fn endpoint(&self) -> &str {
        &self.endpoint
    }

    /// Adjunta un turno a la sesión y devuelve su generación. El último start
    /// manda: una generación anterior que haga drop no desactiva el turno nuevo.
    pub(crate) fn attach(&self, session: i64, handler: Handler) -> Result<u64, String> {
        let mut sessions = self
            .sessions
            .lock()
            .map_err(|_| "Session capability unavailable")?;
        let capability = sessions
            .entry(session)
            .or_insert_with(|| SessionCapability {
                secret: format!("{:032x}{}", rand::random::<u128>(), crate::mono::new_id()),
                generation: 0,
                active: false,
                handler: handler.clone(),
            });
        capability.handler = handler;
        capability.generation = capability.generation.wrapping_add(1);
        capability.active = true;
        Ok(capability.generation)
    }

    /// Desadjunta el turno solo si la generación sigue siendo la suya.
    pub(crate) fn detach(&self, session: i64, generation: u64) {
        if let Ok(mut sessions) = self.sessions.lock() {
            if let Some(capability) = sessions.get_mut(&session) {
                if capability.generation == generation {
                    capability.active = false;
                }
            }
        }
    }

    /// El token estable de la sesión, para `environment()`.
    pub(crate) fn token(&self, session: i64) -> Option<String> {
        let sessions = self.sessions.lock().ok()?;
        let capability = sessions.get(&session)?;
        Some(token(&capability.secret, session))
    }

    /// Autentica una llamada y devuelve (handler, turno_activo). None cuando el
    /// token no corresponde a la sesión (comparación en tiempo constante).
    pub(crate) fn authorize(&self, session: i64, presented: &str) -> Option<(Handler, bool)> {
        let sessions = self.sessions.lock().ok()?;
        let capability = sessions.get(&session)?;
        let expected = token(&capability.secret, session);
        if !constant_time_eq(presented, &expected) {
            return None;
        }
        Some((capability.handler.clone(), capability.active))
    }
}

/// Derivación de token compartida por todos los bridges: Sha256(secret:sesión).
pub(crate) fn token(secret: &str, session: i64) -> String {
    Sha256::digest(format!("{secret}:{session}").as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

pub(crate) fn constant_time_eq(a: &str, b: &str) -> bool {
    a.len() == b.len()
        && a.bytes()
            .zip(b.bytes())
            .fold(0u8, |diff, (x, y)| diff | (x ^ y))
            == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hub() -> Arc<TurnHub> {
        static SLOT: OnceLock<Mutex<Option<Arc<TurnHub>>>> = OnceLock::new();
        TurnHub::get(&SLOT, "test", 4, |_stream, _hub| {}).unwrap()
    }

    #[test]
    fn credentials_are_stable_across_turns_of_the_same_session() {
        let hub = hub();
        let handler: Handler = Arc::new(|_, _| Ok("ok".into()));
        let first = hub.attach(7, handler.clone()).unwrap();
        let token_first = hub.token(7).unwrap();
        hub.detach(7, first);
        let second = hub.attach(7, handler).unwrap();
        let token_second = hub.token(7).unwrap();
        assert_ne!(first, second, "la generación avanza por turno");
        assert_eq!(
            token_first, token_second,
            "el token debe ser estable entre turnos de la misma sesión"
        );
        assert_eq!(hub.endpoint(), hub.endpoint());
    }

    #[test]
    fn detach_only_applies_to_the_matching_generation() {
        let hub = hub();
        let handler: Handler = Arc::new(|_, _| Ok("ok".into()));
        let first = hub.attach(9, handler.clone()).unwrap();
        let second = hub.attach(9, handler).unwrap();
        // El drop del turno viejo no apaga el turno nuevo.
        hub.detach(9, first);
        let (_, active) = hub.authorize(9, &hub.token(9).unwrap()).unwrap();
        assert!(active);
        hub.detach(9, second);
        let (_, active) = hub.authorize(9, &hub.token(9).unwrap()).unwrap();
        assert!(!active);
    }

    #[test]
    fn authorize_rejects_wrong_tokens_and_unknown_sessions() {
        let hub = hub();
        let handler: Handler = Arc::new(|_, _| Ok("ok".into()));
        hub.attach(11, handler).unwrap();
        let good = hub.token(11).unwrap();
        assert!(hub.authorize(11, &good).is_some());
        assert!(hub.authorize(11, "not-the-token").is_none());
        assert!(hub.authorize(12, &good).is_none());
        // La puerta de turno: sin turno activo no se sirve.
        let generation = hub.attach(11, Arc::new(|_, _| Ok("ok".into()))).unwrap();
        hub.detach(11, generation);
        let (_, active) = hub.authorize(11, &good).unwrap();
        assert!(!active);
    }

    #[test]
    fn constant_time_eq_rejects_different_lengths_and_content() {
        assert!(constant_time_eq("abc", "abc"));
        assert!(!constant_time_eq("abc", "abd"));
        assert!(!constant_time_eq("abc", "abcd"));
        assert!(!constant_time_eq("", "x"));
        assert!(constant_time_eq("", ""));
    }
}
