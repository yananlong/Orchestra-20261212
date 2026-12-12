use std::sync::Arc;

use pecunia_core::domain::SystemClock;
use pecunia_ledger::GatewayClient;
use pecunia_server::{Settings, build_app, build_state};

#[tokio::main]
async fn main() {
    tracing_subscriber::fmt().with_env_filter(tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into())).init();
    let settings = match Settings::from_env() {
        Ok(s) => s,
        Err(e) => {
            eprintln!("configuration error: {e}");
            std::process::exit(2);
        }
    };
    // Connect to a configured gateway, or start the bundled one on the data dir.
    let (client, _gw) = match (&settings.gateway_url, &settings.gateway_token) {
        (Some(u), Some(t)) => (GatewayClient::new(u, t), None),
        _ => match pecunia_ledger::testing::spawn_gateway_in(&settings.data_dir.join("graph")) {
            Ok(h) => (h.client(), Some(h)),
            Err(e) => {
                eprintln!("cannot start graph gateway: {e}");
                std::process::exit(2);
            }
        },
    };
    let bind = settings.bind.clone();
    let state = match build_state(settings, client, Arc::new(SystemClock)).await {
        Ok(s) => s,
        Err(e) => {
            eprintln!("startup failed: {e}");
            std::process::exit(2);
        }
    };
    let listener = tokio::net::TcpListener::bind(&bind).await.expect("bind");
    tracing::info!("pecunia listening on {bind}; ready={}", state.ready());
    axum::serve(listener, build_app(state)).await.expect("serve");
}
