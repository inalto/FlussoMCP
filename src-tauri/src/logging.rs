//! Logging: stderr plus a daily rolling file in `<data>/logs` (7 files kept).
//! Level from `RUST_LOG`, default `info` (and `warn` for chatty dependencies).
//! Nothing logged by FlussoMCP contains secrets, passwords or API keys.

use std::path::Path;
use std::sync::OnceLock;

use tracing_appender::non_blocking::WorkerGuard;
use tracing_subscriber::EnvFilter;
use tracing_subscriber::layer::SubscriberExt as _;
use tracing_subscriber::util::SubscriberInitExt as _;

static GUARD: OnceLock<WorkerGuard> = OnceLock::new();

const DEFAULT_FILTER: &str = "info,tao=warn,wry=warn,hyper=warn,reqwest=warn,rustls=warn,async_imap=warn";

pub fn init(logs_dir: &Path) {
    let filter = || EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new(DEFAULT_FILTER));
    let stderr = tracing_subscriber::fmt::layer().with_writer(std::io::stderr).with_target(false);
    let file = tracing_appender::rolling::Builder::new()
        .rotation(tracing_appender::rolling::Rotation::DAILY)
        .filename_prefix("flussomcp")
        .filename_suffix("log")
        .max_log_files(7)
        .build(logs_dir);
    let registry = tracing_subscriber::registry().with(filter());
    let result = match file {
        Ok(appender) => {
            let (writer, guard) = tracing_appender::non_blocking(appender);
            let _ = GUARD.set(guard);
            registry.with(stderr).with(tracing_subscriber::fmt::layer().with_writer(writer).with_ansi(false)).try_init()
        }
        Err(e) => {
            eprintln!("FlussoMCP: file logging disabled ({e})");
            registry.with(stderr).try_init()
        }
    };
    // An error only means a subscriber is already installed: keep that one.
    drop(result);
}
