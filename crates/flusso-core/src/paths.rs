//! Data directory layout.
//!
//! Default location (via `directories`, local data dir):
//! - Windows: `%LOCALAPPDATA%\flussomcp\FlussoMCP\data`
//! - macOS:   `~/Library/Application Support/app.flussomcp.FlussoMCP`
//! - Linux:   `$XDG_DATA_HOME/flussomcp` (usually `~/.local/share/flussomcp`)
//!
//! Override with the `FLUSSO_DATA_DIR` environment variable (tests, portable installs).

use std::path::{Path, PathBuf};

use crate::error::{CoreError, Result};

/// Environment variable overriding the data directory.
pub const DATA_DIR_ENV: &str = "FLUSSO_DATA_DIR";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DataPaths {
    pub root: PathBuf,
}

impl DataPaths {
    /// `FLUSSO_DATA_DIR` if set and non-empty, otherwise the per-OS default.
    pub fn resolve() -> Result<Self> {
        if let Some(dir) = std::env::var_os(DATA_DIR_ENV).filter(|v| !v.is_empty()) {
            return Ok(Self::at(dir));
        }
        let dirs = directories::ProjectDirs::from("app", "flussomcp", "FlussoMCP")
            .ok_or_else(|| CoreError::DataDir("cannot determine the user home directory".into()))?;
        Ok(Self::at(dirs.data_local_dir()))
    }

    /// Layout rooted at an explicit directory.
    pub fn at(root: impl AsRef<Path>) -> Self {
        Self { root: root.as_ref().to_path_buf() }
    }

    /// Creates the root and the sub-directories.
    pub fn ensure(&self) -> Result<()> {
        for dir in [&self.root, &self.backups_dir(), &self.logs_dir()] {
            std::fs::create_dir_all(dir)
                .map_err(|e| CoreError::DataDir(format!("cannot create {}: {e}", dir.display())))?;
        }
        Ok(())
    }

    /// SQLite database.
    pub fn db_path(&self) -> PathBuf {
        self.root.join("flusso.db")
    }

    pub fn backups_dir(&self) -> PathBuf {
        self.root.join("backups")
    }

    pub fn logs_dir(&self) -> PathBuf {
        self.root.join("logs")
    }

    /// Fallback location of the vault master key (when the OS keychain is unavailable).
    pub fn master_key_path(&self) -> PathBuf {
        self.root.join("master.key")
    }

    /// Marker file naming a backup to restore at next start (see `config::schedule_restore`).
    pub fn restore_marker_path(&self) -> PathBuf {
        self.root.join("restore.pending")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout() {
        let tmp = tempfile::tempdir().unwrap();
        let p = DataPaths::at(tmp.path());
        p.ensure().unwrap();
        assert!(p.backups_dir().is_dir());
        assert!(p.db_path().ends_with("flusso.db"));
        assert!(DataPaths::resolve().is_ok());
    }
}
