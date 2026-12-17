//! `flusso-bridge`: stdio MCP client side of FlussoMCP. Reads JSON-RPC on stdin, forwards it to
//! the FlussoMCP HTTP endpoint and writes the answers to stdout. Logs go to stderr only.

use std::process::ExitCode;
use std::sync::Arc;

use flusso_bridge::{ArgError, Bridge, USAGE, parse_args, run};

#[tokio::main]
async fn main() -> ExitCode {
    let config = match parse_args(std::env::args().skip(1), |name| std::env::var(name).ok()) {
        Ok(config) => config,
        Err(ArgError::Help) => {
            print!("{USAGE}");
            return ExitCode::SUCCESS;
        }
        Err(err) => {
            eprintln!("flusso-bridge: {err}\n\n{USAGE}");
            return ExitCode::from(2);
        }
    };

    eprintln!("flusso-bridge: endpoint {}", config.url);
    let bridge = match Bridge::new(config) {
        Ok(bridge) => Arc::new(bridge),
        Err(err) => {
            eprintln!("flusso-bridge: impossibile inizializzare il client HTTP: {err}");
            return ExitCode::FAILURE;
        }
    };

    match run(bridge, tokio::io::stdin(), tokio::io::stdout()).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("flusso-bridge: errore di I/O: {err}");
            ExitCode::FAILURE
        }
    }
}
