use nativecode_relay::postgres::{self, PostgresStore};
use nativecode_relay::{router, AppState, Config, JwtVerifier};
use std::net::SocketAddr;
use std::sync::Arc;
use tokio::net::TcpListener;

fn main() {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();
    if let Err(error) = run() {
        log::error!("nativecode-relay failed: {error}");
        std::process::exit(1);
    }
}

#[tokio::main]
async fn run() -> Result<(), String> {
    let config = Config::from_env()?;
    let pool = postgres::connect(&config.database_url).await?;
    postgres::migrate(&pool).await?;
    let verifier = JwtVerifier::new(config.verifier_config());
    let state = AppState::with_limits(
        Arc::new(PostgresStore::new(pool)),
        Arc::new(verifier),
        config.limits.clone(),
    );

    let listener = TcpListener::bind(config.bind_addr)
        .await
        .map_err(|error| format!("could not bind {}: {error}", config.bind_addr))?;
    log::info!(
        "nativecode-relay {} listening on {} (public {}, issuer {})",
        env!("CARGO_PKG_VERSION"),
        listener
            .local_addr()
            .map(|addr| addr.to_string())
            .unwrap_or_else(|_| config.bind_addr.to_string()),
        config.public_url,
        config.oidc_issuer
    );

    let app = router(state.clone());
    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .with_graceful_shutdown(shutdown_signal(state))
    .await
    .map_err(|error| format!("server error: {error}"))
}

async fn shutdown_signal(state: AppState) {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let terminate = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut signal) => {
                signal.recv().await;
            }
            Err(_) => std::future::pending::<()>().await,
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => {},
        _ = terminate => {},
    }
    log::info!("shutting down relay connections");
    state.hubs.close_all(
        nativecode_relay::relay::CLOSE_GOING_AWAY,
        "server shutting down",
    );
}
