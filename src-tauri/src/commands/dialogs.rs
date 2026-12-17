//! Native file dialogs awaited from async commands (callback API + oneshot channel, so no
//! runtime thread blocks while the dialog is open).

use std::path::PathBuf;

use tauri::AppHandle;
use tauri_plugin_dialog::{DialogExt, FilePath};
use tokio::sync::oneshot;

use crate::error::{CmdError, CmdResult};

fn to_path(p: Option<FilePath>) -> CmdResult<Option<PathBuf>> {
    match p {
        None => Ok(None),
        Some(fp) => {
            fp.into_path().map(Some).map_err(|e| CmdError::internal(format!("Percorso scelto non valido: {e}")))
        }
    }
}

async fn wait(rx: oneshot::Receiver<Option<FilePath>>) -> CmdResult<Option<PathBuf>> {
    // A dropped sender means the dialog was closed without an answer: treat it as cancelled.
    to_path(rx.await.unwrap_or(None))
}

/// "Save as" dialog. `None` when cancelled.
pub async fn save_file(
    app: &AppHandle,
    title: &str,
    default_name: &str,
    filter_name: &str,
    extensions: &[&str],
) -> CmdResult<Option<PathBuf>> {
    let (tx, rx) = oneshot::channel();
    let mut builder = app.dialog().file().set_title(title).set_file_name(default_name);
    if !extensions.is_empty() {
        builder = builder.add_filter(filter_name, extensions);
    }
    builder.save_file(move |p| {
        let _ = tx.send(p);
    });
    wait(rx).await
}

/// "Open file" dialog. `None` when cancelled.
pub async fn open_file(
    app: &AppHandle,
    title: &str,
    filter_name: &str,
    extensions: &[&str],
) -> CmdResult<Option<PathBuf>> {
    let (tx, rx) = oneshot::channel();
    let mut builder = app.dialog().file().set_title(title);
    if !extensions.is_empty() {
        builder = builder.add_filter(filter_name, extensions);
    }
    builder.pick_file(move |p| {
        let _ = tx.send(p);
    });
    wait(rx).await
}

/// Directory picker. `None` when cancelled.
pub async fn pick_folder(app: &AppHandle, title: &str) -> CmdResult<Option<PathBuf>> {
    let (tx, rx) = oneshot::channel();
    app.dialog().file().set_title(title).pick_folder(move |p| {
        let _ = tx.send(p);
    });
    wait(rx).await
}
