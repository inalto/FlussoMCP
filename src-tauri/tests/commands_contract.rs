//! Guards the Tauri command contract against silent drift.
//!
//! - Every command declared in `src/lib/api/commands.ts` (`interface Commands`) is registered
//!   in the invoke handler (`flusso_desktop::COMMAND_NAMES`), and vice versa.
//! - For every command, the argument keys sent by the UI are exactly the parameters of the
//!   Rust function (excluding injected `State` / `AppHandle` / `Window` parameters), with
//!   optional TS keys (`key?:`) mapped to `Option<_>` parameters. All commands use
//!   `rename_all = "snake_case"`, so the names must be identical.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use regex::Regex;

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).parent().expect("src-tauri has a parent").to_path_buf()
}

/// Argument key -> optional?
type Args = BTreeMap<String, bool>;

/// Parses `interface Commands { name: { args: {...} | NoArgs; result: ... }; ... }`.
fn ts_commands() -> BTreeMap<String, Args> {
    let src = std::fs::read_to_string(repo_root().join("src/lib/api/commands.ts")).expect("read commands.ts");
    let start = src.find("export interface Commands {").expect("interface Commands");
    let body = &src[start..];
    // The interface ends at the first line that is exactly "}".
    let end = body.find("\n}\n").expect("end of interface Commands");
    let body = &body[..end];
    // Strip comments.
    let body = Regex::new(r"(?s)/\*.*?\*/").unwrap().replace_all(body, "");
    let body = Regex::new(r"//[^\n]*").unwrap().replace_all(&body, "");

    let entry =
        Regex::new(r"(?s)\b([a-z][a-z0-9_]*)\s*:\s*\{\s*args\s*:\s*(NoArgs|\{(.*?)\})\s*;\s*result\s*:").unwrap();
    let key = Regex::new(r"([A-Za-z_][A-Za-z0-9_]*)(\?)?\s*:").unwrap();
    let mut out = BTreeMap::new();
    for cap in entry.captures_iter(&body) {
        let name = cap[1].to_owned();
        let mut args = Args::new();
        if let Some(inner) = cap.get(3) {
            for k in key.captures_iter(inner.as_str()) {
                args.insert(k[1].to_owned(), k.get(2).is_some());
            }
        }
        assert!(out.insert(name.clone(), args).is_none(), "duplicate TS command {name}");
    }
    out
}

/// Splits a parameter list on top-level commas (ignores commas inside `<...>` / `(...)`).
fn split_params(params: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut depth = 0i32;
    let mut cur = String::new();
    for ch in params.chars() {
        match ch {
            '<' | '(' | '[' => depth += 1,
            '>' | ')' | ']' => depth -= 1,
            ',' if depth == 0 => {
                out.push(std::mem::take(&mut cur));
                continue;
            }
            _ => {}
        }
        cur.push(ch);
    }
    out.push(cur);
    out.into_iter().map(|s| s.trim().to_owned()).filter(|s| !s.is_empty()).collect()
}

/// Parses every `#[tauri::command(rename_all = "snake_case")] pub async fn name(...)`.
fn rust_commands() -> BTreeMap<String, Args> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/commands");
    let cmd = Regex::new(
        r#"(?s)#\[tauri::command\(rename_all = "snake_case"\)\]\s*(?:///[^\n]*\n\s*)*pub async fn ([a-z0-9_]+)\s*\((.*?)\)\s*->"#,
    )
    .unwrap();
    let any_cmd = Regex::new(r"(?m)^\s*#\[tauri::command").unwrap();
    let mut out = BTreeMap::new();
    for entry in std::fs::read_dir(&dir).expect("read src/commands") {
        let path = entry.expect("dir entry").path();
        if path.extension().is_none_or(|e| e != "rs") {
            continue;
        }
        let src = std::fs::read_to_string(&path).expect("read command file");
        let declared = any_cmd.find_iter(&src).count();
        let mut parsed = 0;
        for cap in cmd.captures_iter(&src) {
            parsed += 1;
            let mut args = Args::new();
            for p in split_params(&cap[2]) {
                let (name, ty) = p.split_once(':').expect("typed parameter");
                let ty = ty.trim();
                if ["State<", "AppHandle", "Window", "WebviewWindow"].iter().any(|t| ty.starts_with(t)) {
                    continue;
                }
                args.insert(name.trim().to_owned(), ty.starts_with("Option<"));
            }
            assert!(out.insert(cap[1].to_owned(), args).is_none(), "duplicate Rust command {}", &cap[1]);
        }
        assert_eq!(
            declared,
            parsed,
            "{}: every command must be `#[tauri::command(rename_all = \"snake_case\")] pub async fn`",
            path.display()
        );
    }
    out
}

#[test]
fn every_ts_command_is_registered_and_vice_versa() {
    let ts: BTreeSet<String> = ts_commands().into_keys().collect();
    assert!(ts.len() >= 70, "parsed too few TS commands ({}): parser broken?", ts.len());
    let registered: BTreeSet<String> = flusso_desktop::COMMAND_NAMES.iter().map(|s| (*s).to_owned()).collect();
    assert_eq!(registered.len(), flusso_desktop::COMMAND_NAMES.len(), "duplicate in the invoke handler");
    let missing: Vec<_> = ts.difference(&registered).collect();
    let extra: Vec<_> = registered.difference(&ts).collect();
    assert!(missing.is_empty(), "commands in commands.ts not registered in Rust: {missing:?}");
    assert!(extra.is_empty(), "commands registered in Rust but not in commands.ts: {extra:?}");
}

#[test]
fn argument_names_match() {
    let ts = ts_commands();
    let rs = rust_commands();
    let registered: BTreeSet<&str> = flusso_desktop::COMMAND_NAMES.iter().copied().collect();
    let implemented: BTreeSet<&str> = rs.keys().map(String::as_str).collect();
    assert_eq!(registered, implemented, "registered commands vs `pub async fn` commands in src/commands");
    for (name, ts_args) in &ts {
        let rs_args = rs.get(name).unwrap_or_else(|| panic!("no Rust command {name}"));
        let ts_keys: BTreeSet<_> = ts_args.keys().collect();
        let rs_keys: BTreeSet<_> = rs_args.keys().collect();
        assert_eq!(ts_keys, rs_keys, "argument names of {name}");
        for (k, optional) in ts_args {
            assert_eq!(
                rs_args[k], *optional,
                "{name}.{k}: TS optional (`?:`) must map to Option<_> in Rust and vice versa"
            );
        }
    }
}
