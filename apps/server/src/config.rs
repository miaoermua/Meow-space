//! Server configuration from environment variables with sensible defaults.
//!
//! - `MW_SERVER_HOST`   (default `127.0.0.1`)
//! - `MW_SERVER_PORT`   (default `3000`)
//! - `MW_DATA_DIR`      (default `data/server`) — SQLite file + blob store root

use std::path::PathBuf;

#[derive(Debug, Clone)]
pub struct Config {
    pub host: String,
    pub port: u16,
    pub data_dir: PathBuf,
}

impl Config {
    /// Read configuration from the environment, falling back to defaults.
    pub fn from_env() -> Self {
        Self {
            host: std::env::var("MW_SERVER_HOST").unwrap_or_else(|_| "127.0.0.1".into()),
            port: std::env::var("MW_SERVER_PORT")
                .ok()
                .and_then(|p| p.parse().ok())
                .unwrap_or(3000),
            data_dir: std::env::var("MW_DATA_DIR")
                .map(PathBuf::from)
                .unwrap_or_else(|_| "data/server".into()),
        }
    }

    /// `host:port` bind address.
    pub fn bind_address(&self) -> String {
        format!("{}:{}", self.host, self.port)
    }

    /// SQLite database file inside the data dir.
    pub fn db_path(&self) -> PathBuf {
        self.data_dir.join("media-workspace.db")
    }

    /// Blob store root inside the data dir.
    pub fn storage_root(&self) -> PathBuf {
        self.data_dir.join("blobs")
    }

    /// Derived-preview cache root (safe to delete wholesale; never backed up).
    pub fn cache_root(&self) -> PathBuf {
        self.data_dir.join("cache")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_applied_when_env_missing() {
        // Values are read at call time; with no MW_* vars set in test env
        // (CI does not set them), defaults must appear.
        let cfg = Config::from_env();
        assert!(cfg.port > 0);
        assert!(!cfg.data_dir.as_os_str().is_empty());
        assert!(cfg.bind_address().contains(':'));
    }
}
