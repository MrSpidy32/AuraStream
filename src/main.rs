use aurastream::bot::{BotCtx, register_handlers, spawn_expiry_reaper};
use aurastream::config::{Config, RunMode};
use aurastream::db::MetaDb;
use aurastream::fleet::Fleet;
use aurastream::metrics::Metrics;
use aurastream::server::{AppState, build_router};
use aurastream::shortener::Shortener;
use aurastream::streaming::StreamEngine;
use auragram::Dispatcher;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::net::TcpListener;
use tracing::{debug, info, warn};

fn spawn_keepalive(cfg: Arc<Config>) {
    let Some(url) = cfg.keepalive_url.clone() else {
        return;
    };
    let interval_secs = cfg.keepalive_interval_secs;
    let Ok(client) = reqwest::Client::builder()
        .timeout(Duration::from_secs(15))
        .build()
    else {
        warn!("failed to build HTTP client for keepalive self-ping");
        return;
    };
    info!(url = %url, interval_secs, "self-ping keepalive enabled");
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_secs(interval_secs));
        // Skip immediate tick so the listener is already accepting connections.
        tick.tick().await;
        loop {
            tick.tick().await;
            match client.get(&url).send().await {
                Ok(resp) if resp.status().is_success() => {
                    debug!(url = %url, status = resp.status().as_u16(), "keepalive self-ping ok");
                }
                Ok(resp) => {
                    warn!(url = %url, status = resp.status().as_u16(), "keepalive self-ping returned non-2xx");
                }
                Err(err) => {
                    warn!(url = %url, error = %err, "keepalive self-ping failed");
                }
            }
        }
    });
}

#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "aurastream=info".into()),
        )
        .init();

    let cfg = Arc::new(Config::from_env()?);
    std::fs::create_dir_all(&cfg.data_dir)?;
    let db = MetaDb::open(cfg.data_dir.join("metadata.redb"))?;
    for uid in &cfg.premium_users {
        if let Err(err) = db.set_premium(*uid, true) {
            tracing::warn!(user_id = uid, error = %err, "failed to sync premium user into db");
        }
    }
    let fleet = Fleet::init(&cfg).await?;
    if cfg.flog_channel < -1_000_000_000_000 {
        let mut reachable = 0usize;
        for fc in &fleet.clients {
            if fleet.resolve_channel_input(fc, cfg.flog_channel).await.is_some() {
                reachable += 1;
            } else {
                tracing::warn!(
                    label = %fc.label,
                    username = %fc.username,
                    channel = cfg.flog_channel,
                    "fleet client could not resolve FLOG_CHANNEL"
                );
            }
        }
        info!(
            channel = cfg.flog_channel,
            reachable,
            total = fleet.clients.len(),
            "dump channel fleet access check complete"
        );
    }
    let engine = StreamEngine::from_config(&cfg);
    let metrics = Metrics::new();
    metrics.spawn_sampler_with_db(Some(db.clone()));
    let shortener = Shortener::from_config(&cfg);
    let start_time = Instant::now();

    let bot_ctx = BotCtx {
        config: cfg.clone(),
        db: db.clone(),
        fleet: fleet.clone(),
        engine: engine.clone(),
        shortener,
        start_time,
    };

    if cfg.mode == RunMode::Primary {
        spawn_expiry_reaper(bot_ctx.clone());
        let dispatcher = Dispatcher::new(fleet.primary.client.clone());
        register_handlers(&dispatcher, bot_ctx).await;
        tokio::spawn(async move {
            dispatcher.run_forever().await;
        });
        info!("telegram dispatcher started in primary mode");
    } else {
        info!("running in secondary mode (HTTP streaming worker only)");
    }

    let app = build_router(AppState {
        config: cfg.clone(),
        db,
        fleet: Some(fleet.clone()),
        engine,
        metrics,
        start_time,
    });

    let addr = format!("{}:{}", cfg.bind_address, cfg.port);
    let listener = TcpListener::bind(&addr).await?;
    spawn_keepalive(cfg.clone());
    info!(
        addr = %addr,
        public_url = %cfg.public_base_url,
        bot = %fleet.primary.username,
        clients = fleet.clients.len(),
        "AuraStream HTTP server listening"
    );

    axum::serve(listener, app)
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
            info!("shutdown signal received");
        })
        .await?;

    Ok(())
}
