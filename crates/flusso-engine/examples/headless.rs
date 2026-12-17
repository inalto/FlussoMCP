//! Headless FlussoMCP: the real store, vault, backends and MCP server without the desktop GUI.
//!
//! ```text
//! cargo run -p flusso-engine --example headless                 # serve until Ctrl-C
//! cargo run -p flusso-engine --example headless -- --bridge <path to flusso-bridge>
//! ```
//!
//! It creates a throw-away data dir and a temporary local folder ("Prova", read-write, with a
//! `hello.txt`), an API key that may execute, and starts the MCP server on a free port of
//! 127.0.0.1. The MCP URL and the (throw-away) key are printed on stdout.
//!
//! With `--bridge <exe>` it instead runs a smoke test of `flusso-bridge`: it pipes `initialize`,
//! `notifications/initialized` and `tools/list` through the bridge's stdin and checks the answers,
//! then exits with status 0 (or 1 on failure). Pending actions stay in the queue and can be
//! approved from another process only through the GUI, so this example approves nothing.

use std::io::{BufRead, BufReader, Write};
use std::process::{Command, Stdio};
use std::sync::Arc;

use flusso_core::models::{
    ApiKeyInput, ApiKeyScopes, CATEGORY_DOCUMENTS_ID, FolderAccess, FolderConfig, FolderInput, LocalConfig,
};
use flusso_core::{DataPaths, EventBus, SecretVault, Store};
use flusso_engine::Engine;
use serde_json::Value;

type AnyResult<T> = Result<T, Box<dyn std::error::Error + Send + Sync>>;

#[tokio::main]
async fn main() {
    if let Err(e) = run().await {
        eprintln!("headless: {e}");
        std::process::exit(1);
    }
}

async fn run() -> AnyResult<()> {
    let mut args = std::env::args().skip(1);
    let mut bridge = None;
    while let Some(a) = args.next() {
        match a.as_str() {
            "--bridge" => bridge = Some(args.next().ok_or("--bridge needs the path of flusso-bridge")?),
            other => return Err(format!("unknown argument {other}").into()),
        }
    }

    let data = tempfile::tempdir()?;
    let root = tempfile::tempdir()?;
    std::fs::write(root.path().join("hello.txt"), "Ciao dal FlussoMCP headless\n")?;

    let paths = DataPaths::at(data.path());
    paths.ensure()?;
    let store = Store::open(paths.db_path())?;
    let vault = SecretVault::open_file_only(store.clone(), &paths)?;
    store.create_folder(&FolderInput {
        category_id: CATEGORY_DOCUMENTS_ID.into(),
        name: "Prova".into(),
        config: FolderConfig::Local(LocalConfig { path: root.path().to_string_lossy().into_owned() }),
        access: FolderAccess::ReadWrite,
        enabled: true,
        tag_ids: None,
    })?;
    let key = store.create_api_key(&ApiKeyInput {
        name: "Headless".into(),
        scopes: ApiKeyScopes { allow_execute: true, ..ApiKeyScopes::default() },
        note: Some("throw-away key of the headless example".into()),
        expires_at: None,
    })?;

    flusso_files::install_crypto_provider();
    let engine = Engine::new(
        store,
        vault,
        Arc::new(flusso_mail::ImapSmtpBackend::new()),
        Arc::new(flusso_files::FilesBackend::new()),
        EventBus::default(),
    );
    let status = engine.start_at("127.0.0.1:0".parse()?).await?;
    let url = status.url.clone();
    println!("MCP url: {url}");
    println!("API key: {}", key.plaintext);
    println!("data dir: {}", data.path().display());

    let outcome = match bridge {
        Some(exe) => {
            let key = key.plaintext.clone();
            let url = url.clone();
            tokio::task::spawn_blocking(move || bridge_smoke(&exe, &url, &key)).await?
        }
        None => {
            println!("Serving; press Ctrl-C to stop.");
            tokio::signal::ctrl_c().await?;
            Ok(())
        }
    };
    engine.stop().await;
    outcome
}

/// Pipes three JSON-RPC lines through the bridge and checks the two answers.
fn bridge_smoke(exe: &str, url: &str, key: &str) -> AnyResult<()> {
    let mut child = Command::new(exe)
        .arg("--url")
        .arg(url)
        .env("FLUSSO_API_KEY", key)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()?;
    {
        let mut stdin = child.stdin.take().ok_or("no stdin")?;
        writeln!(
            stdin,
            r#"{{"jsonrpc":"2.0","id":1,"method":"initialize","params":{{"protocolVersion":"2025-06-18","capabilities":{{}},"clientInfo":{{"name":"bridge-smoke","version":"1"}}}}}}"#
        )?;
        writeln!(stdin, r#"{{"jsonrpc":"2.0","method":"notifications/initialized"}}"#)?;
        writeln!(stdin, r#"{{"jsonrpc":"2.0","id":2,"method":"tools/list"}}"#)?;
        // stdin dropped here: the bridge exits after answering.
    }
    let stdout = child.stdout.take().ok_or("no stdout")?;
    let mut answers = Vec::new();
    for line in BufReader::new(stdout).lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        answers.push(serde_json::from_str::<Value>(&line)?);
    }
    let status = child.wait()?;
    if !status.success() {
        return Err(format!("flusso-bridge exited with {status}").into());
    }
    let by_id = |id: i64| answers.iter().find(|a| a["id"] == id).cloned();
    let init = by_id(1).ok_or("no answer to initialize")?;
    let version = init["result"]["protocolVersion"].as_str().ok_or(format!("bad initialize answer: {init}"))?;
    let list = by_id(2).ok_or("no answer to tools/list")?;
    let tools = list["result"]["tools"].as_array().ok_or(format!("bad tools/list answer: {list}"))?;
    if answers.len() != 2 {
        return Err(format!("expected 2 answers (the notification gets none), got {}", answers.len()).into());
    }
    println!("bridge OK: protocol {version}, {} tools listed, notification answered silently", tools.len());
    Ok(())
}
