//! File logging for the GUI.
//!
//! Writes to the same `app.log` that `finalclues logs` tails, using
//! [`foxai_core::paths`] for the location. When Sentry is initialized (see
//! [`crate::telemetry::init_sentry`]) the `sentry-tracing` layer is added too,
//! so `error!` becomes a Sentry event and `warn!` a breadcrumb (C11 §1). The
//! layer scrubs home paths and drops content breadcrumbs in `before_send`.

use foxai_core::paths;
use tracing_subscriber::EnvFilter;
use tracing_subscriber::layer::SubscriberExt as _;
use tracing_subscriber::util::SubscriberInitExt as _;

/// Initialize `tracing` to `<data>/logs/app.log`. The returned guard must stay
/// alive until the process exits.
pub fn init() -> Option<tracing_appender::non_blocking::WorkerGuard> {
    let dir = paths::log_dir().ok()?;
    std::fs::create_dir_all(&dir).ok()?;

    let appender = tracing_appender::rolling::never(&dir, "app.log");
    let (writer, guard) = tracing_appender::non_blocking(appender);
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));

    let subscriber = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(writer)
        .with_ansi(false)
        .finish();

    if crate::telemetry::sentry_enabled() {
        // Errors become events, warnings become breadcrumbs; `before_send`
        // scrubs the rest.
        let _ = subscriber
            .with(sentry::integrations::tracing::layer())
            .try_init();
    } else {
        let _ = subscriber.try_init();
    }
    Some(guard)
}
