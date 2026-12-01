//! Where config and session live. `WINDESHEIM_CONFIG_DIR` / `WINDESHEIM_STATE_DIR` override.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::SessionError;

#[derive(Debug, Clone)]
pub struct Paths {
    pub config_dir: PathBuf,
    pub state_dir: PathBuf,
}

impl Paths {
    pub fn detect() -> Self {
        let dirs = directories::ProjectDirs::from("", "", "windesheim-mcp");
        let env = |k: &str| {
            std::env::var_os(k)
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
        };
        let config_dir = env("WINDESHEIM_CONFIG_DIR")
            .or_else(|| dirs.as_ref().map(|d| d.config_dir().to_path_buf()))
            .unwrap_or_else(|| PathBuf::from(".windesheim-mcp"));
        let state_dir = env("WINDESHEIM_STATE_DIR")
            .or_else(|| {
                dirs.as_ref()
                    .map(|d| d.state_dir().unwrap_or(d.data_local_dir()).to_path_buf())
            })
            .unwrap_or_else(|| PathBuf::from(".windesheim-mcp"));
        Self {
            config_dir,
            state_dir,
        }
    }

    /// Both dirs inside `dir` (tests).
    pub fn in_dir(dir: &Path) -> Self {
        Self {
            config_dir: dir.join("config"),
            state_dir: dir.join("state"),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Config {
    pub account: Option<String>,
}

impl Config {
    fn path(paths: &Paths) -> PathBuf {
        paths.config_dir.join("config.json")
    }

    pub fn load(paths: &Paths) -> Result<Self, SessionError> {
        let path = Self::path(paths);
        match std::fs::read(&path) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(|e| {
                SessionError::Config(format!(
                    "config file {} is not valid JSON: {e}",
                    path.display()
                ))
            }),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e.into()),
        }
    }

    pub fn save(&self, paths: &Paths) -> Result<(), SessionError> {
        std::fs::create_dir_all(&paths.config_dir)?;
        let json = serde_json::to_vec_pretty(self).map_err(|_| SessionError::Corrupt)?;
        std::fs::write(Self::path(paths), json)?;
        Ok(())
    }

    /// `WINDESHEIM_ACCOUNT` wins over the config file.
    pub fn account(&self) -> Option<String> {
        std::env::var("WINDESHEIM_ACCOUNT")
            .ok()
            .filter(|a| !a.trim().is_empty())
            .map(|a| normalize_account(&a))
            .or_else(|| self.account.clone())
    }
}

/// `S1234567` → `s1234567@student.windesheim.nl`; full addresses are lowercased.
pub fn normalize_account(input: &str) -> String {
    let t = input.trim().to_ascii_lowercase();
    if t.contains('@') {
        t
    } else {
        format!("{t}@student.windesheim.nl")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_accounts() {
        assert_eq!(
            normalize_account(" S1234567 "),
            "s1234567@student.windesheim.nl"
        );
        assert_eq!(normalize_account("P1@Windesheim.nl"), "p1@windesheim.nl");
    }

    #[test]
    fn config_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::in_dir(dir.path());
        assert_eq!(Config::load(&paths).unwrap(), Config::default());
        let cfg = Config {
            account: Some("s1234567@student.windesheim.nl".into()),
        };
        cfg.save(&paths).unwrap();
        assert_eq!(Config::load(&paths).unwrap(), cfg);
    }

    #[test]
    fn invalid_config_json_is_a_config_error() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::in_dir(dir.path());
        std::fs::create_dir_all(&paths.config_dir).unwrap();
        std::fs::write(paths.config_dir.join("config.json"), b"{ account: ").unwrap();
        let err = Config::load(&paths).unwrap_err();
        let SessionError::Config(msg) = &err else {
            panic!("{err:?}")
        };
        assert!(msg.contains("config.json"), "{msg}");
        assert!(msg.contains("is not valid JSON"), "{msg}");
        assert!(err.to_string().contains("is not valid JSON"), "{err}");
    }
}
