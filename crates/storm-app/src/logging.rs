use anyhow::{Context, Result};
use std::path::Path;
use tracing_appender::{
    non_blocking::WorkerGuard,
    rolling::{Builder, Rotation},
};
use tracing_subscriber::{EnvFilter, layer::SubscriberExt, util::SubscriberInitExt};

pub fn init(directory: &Path) -> Result<WorkerGuard> {
    std::fs::create_dir_all(directory).context("Cannot create the log directory")?;
    let file = Builder::new()
        .rotation(Rotation::DAILY)
        .filename_prefix("storm")
        .filename_suffix("log")
        .max_log_files(7)
        .build(directory)
        .context("Cannot open the application log")?;
    let (writer, guard) = tracing_appender::non_blocking(file);
    tracing_subscriber::registry()
        .with(EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")))
        .with(
            tracing_subscriber::fmt::layer()
                .with_ansi(false)
                .with_writer(writer),
        )
        .with(tracing_subscriber::fmt::layer().with_writer(std::io::stderr))
        .try_init()
        .context("Cannot initialize logging")?;
    let previous_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        tracing::error!(%info, "Application panic");
        previous_hook(info);
    }));
    Ok(guard)
}
