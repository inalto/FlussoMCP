//! JSON of the updater states as the shell serializes them.
//!
//! With `FLUSSO_CONTRACT_DUMP=<file>` the samples are written next to it as
//! `<file stem>.desktop.json`; `scripts/check-contract.mjs` type-checks that file too against
//! `UpdateStatus` in `src/lib/api/types.ts`.

use flusso_desktop::updater::{UpdateStatus, release_url};
use serde_json::json;

fn samples() -> Vec<UpdateStatus> {
    let at = chrono::DateTime::parse_from_rfc3339("2026-12-01T10:00:00.000Z").unwrap().to_utc();
    vec![
        UpdateStatus::Idle,
        UpdateStatus::Checking,
        UpdateStatus::Available {
            version: "0.2.0".into(),
            current_version: "0.1.0".into(),
            notes: Some("- Novità".into()),
            pub_date: Some(at),
        },
        UpdateStatus::Available {
            version: "0.2.0".into(),
            current_version: "0.1.0".into(),
            notes: None,
            pub_date: None,
        },
        UpdateStatus::Downloading { version: "0.2.0".into(), downloaded: 1024, total: Some(4096) },
        UpdateStatus::Downloading { version: "0.2.0".into(), downloaded: 1024, total: None },
        UpdateStatus::Ready { version: "0.2.0".into() },
        UpdateStatus::Installing { version: "0.2.0".into() },
        UpdateStatus::UpToDate { checked_at: at, current_version: "0.1.0".into() },
        UpdateStatus::Error { message: "Errore".into(), version: None },
        UpdateStatus::Error { message: "Errore".into(), version: Some("0.2.0".into()) },
        UpdateStatus::Unsupported {
            reason: "deb".into(),
            release_url: release_url("0.2.0"),
            version: "0.2.0".into(),
            current_version: "0.1.0".into(),
            notes: None,
            pub_date: Some(at),
        },
    ]
}

#[test]
fn update_status_samples() {
    let all = serde_json::to_value(samples()).unwrap();
    for s in all.as_array().unwrap() {
        assert!(s["state"].is_string(), "{s}");
    }
    if let Ok(dump) = std::env::var("FLUSSO_CONTRACT_DUMP") {
        // A relative path is taken from the workspace root (cargo runs tests in the crate dir).
        let dump = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join(dump);
        let target = dump.with_extension("desktop.json");
        let doc = json!({ "UpdateStatus[]": all });
        std::fs::write(target, serde_json::to_string_pretty(&doc).unwrap()).unwrap();
    }
}
