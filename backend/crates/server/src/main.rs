use std::sync::Arc;

use pecunia_core::domain::SystemClock;
use pecunia_ledger::GatewayClient;
use pecunia_server::{Settings, build_app, build_state, shutdown_signal};

#[tokio::main]
async fn main() {
    tracing_subscriber::fmt().with_env_filter(tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into())).init();
    // `run` owns the bundled gateway (if any), so it is stopped when `run` returns, on every
    // path, before the process exits (`process::exit` skips destructors).
    let code = run().await;
    if code != 0 {
        std::process::exit(code);
    }
}

async fn run() -> i32 {
    let settings = match Settings::from_env() {
        Ok(s) => s,
        Err(e) => {
            eprintln!("configuration error: {e}");
            return 2;
        }
    };
    // Connect to a configured gateway, or start the bundled one on the data dir.
    let (client, mut gw) = match (&settings.gateway_url, &settings.gateway_token) {
        (Some(u), Some(t)) => (GatewayClient::new(u, t), None),
        _ => match pecunia_ledger::testing::spawn_gateway_in(&settings.data_dir.join("graph")) {
            Ok(h) => (h.client(), Some(h)),
            Err(e) => {
                eprintln!("cannot start graph gateway: {e}");
                return 2;
            }
        },
    };
    let bind = settings.bind.clone();
    let code = match build_state(settings, client, Arc::new(SystemClock)).await {
        Err(e) => {
            eprintln!("startup failed: {e}");
            2
        }
        Ok(state) => match tokio::net::TcpListener::bind(&bind).await {
            Err(e) => {
                eprintln!("cannot bind {bind}: {e}");
                2
            }
            Ok(listener) => {
                tracing::info!("pecunia listening on {bind}; ready={}", state.ready());
                // Pull agents (PECUNIA_AGENT_INTERVAL_SECONDS, default 300, 0 = off), stopped after the server drains.
                let scheduler = pecunia_server::agents::start(state.clone(), pecunia_server::agents::interval_from_env());
                let served = axum::serve(listener, build_app(state.clone())).with_graceful_shutdown(shutdown_signal()).await;
                if let Some(s) = scheduler {
                    s.stop().await;
                }
                // Client calls: end any call still running, so no bridge outlives the server.
                pecunia_server::calls::shutdown(&state).await;
                match served {
                    Ok(()) => 0,
                    Err(e) => {
                        eprintln!("server error: {e}");
                        1
                    }
                }
            }
        },
    };
    // Graceful: SIGTERM the gateway's process group (uv + python), wait for an in-flight
    // submit to finish, SIGKILL only if it hangs. Blocking, so keep it off the runtime.
    if let Some(mut h) = gw.take() {
        let clean = tokio::task::spawn_blocking(move || h.stop_graceful(std::time::Duration::from_secs(10))).await.unwrap_or(false);
        tracing::info!("bundled gateway stopped (clean={clean})");
    }
    code
}
