//! Shared helpers for the integration tests.
#![allow(dead_code)]

use std::sync::Mutex;

use flusso_core::backend::{BackendResult, SecretSink};
use flusso_core::models::{Folder, FolderAccess, FolderConfig};

pub fn folder(config: FolderConfig, access: FolderAccess) -> Folder {
    let ts = flusso_core::now();
    Folder {
        id: "f1".into(),
        category_id: "c1".into(),
        name: "Test".into(),
        config,
        access,
        enabled: true,
        secret_ref: Some("folder:f1".into()),
        created_at: ts,
        updated_at: ts,
        tag_ids: vec![],
    }
}

/// Records every credential update.
#[derive(Default)]
pub struct RecordingSink {
    pub updates: Mutex<Vec<String>>,
}

impl RecordingSink {
    pub fn updates(&self) -> Vec<String> {
        self.updates.lock().map(|v| v.clone()).unwrap_or_default()
    }
}

impl SecretSink for RecordingSink {
    fn update_secret(&self, new_secret: &str) -> BackendResult<()> {
        if let Ok(mut v) = self.updates.lock() {
            v.push(new_secret.to_owned());
        }
        Ok(())
    }
}
