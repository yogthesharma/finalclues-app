//! File logging for the CLI. Nothing secret is ever logged.

use std::env;

use foxai_core::paths;
use tracing_subscriber::EnvFilter;
use tracing_subscriber::layer::SubscriberExt as _;
use tracing_subscriber::util::SubscriberInitExt as _;

/// Initialize `tracing` to a daily file in the data directory. The returned
/// guard must stay alive until the process exits.
pub fn init() -> Option<tracing_appender::non_blocking::WorkerGuard> {
    let dir = paths::log_dir().ok()?;
    std::fs::create_dir_all(&dir).ok()?;

    let appender = tracing_appender::rolling::daily(&dir, "cli.log");
    let (writer, guard) = tracing_appender::non_blocking(appender);
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("warn"));

    let subscriber = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(writer)
        .with_ansi(false)
        .finish();
    if crate::telemetry::sentry_enabled() {
        // `error!` → Sentry event, `warn!` → breadcrumb (C11 §1).
        let _ = subscriber
            .with(sentry::integrations::tracing::layer())
            .try_init();
    } else {
        let _ = subscriber.try_init();
    }

    if env::var_os("RUST_LOG").is_none() {
        tracing::debug!(log_dir = %dir.display(), "file logging initialized");
    }
    Some(guard)
}
