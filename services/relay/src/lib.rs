//! Self-hosted account API and opaque E2E relay for Native Code.
//!
//! See `docs/CLOUD.md` for the architecture, endpoints and operations guide.
pub mod api;
pub mod auth;
pub mod config;
pub mod limits;
pub mod postgres;
pub mod relay;
pub mod store;

pub use api::{router, ApiError, AppState};
pub use auth::{AuthError, JwtVerifier, TokenVerifier, User, VerifierConfig};
pub use config::Config;
pub use limits::{Limits, RateLimits};
pub use store::{Machine, MemoryStore, NewMachine, Store, StoreError};
