//! Secrets live in the OS keychain (Windows Credential Manager, macOS Keychain, Secret Service).

use std::collections::HashMap;
use std::sync::Mutex;

use crate::error::SessionError;

pub const SESSION_KEY: &str = "session-key";

pub fn password_key(account: &str) -> String {
    format!("password:{account}")
}

pub trait SecretStore: Send + Sync {
    fn get(&self, key: &str) -> Result<Option<Vec<u8>>, SessionError>;
    fn set(&self, key: &str, value: &[u8]) -> Result<(), SessionError>;
    fn delete(&self, key: &str) -> Result<(), SessionError>;
}

/// A shared store (e.g. `Arc<dyn SecretStore>` in the MCP server) is a store too.
impl<T: SecretStore + ?Sized> SecretStore for std::sync::Arc<T> {
    fn get(&self, key: &str) -> Result<Option<Vec<u8>>, SessionError> {
        (**self).get(key)
    }

    fn set(&self, key: &str, value: &[u8]) -> Result<(), SessionError> {
        (**self).set(key, value)
    }

    fn delete(&self, key: &str) -> Result<(), SessionError> {
        (**self).delete(key)
    }
}

pub struct KeyringStore {
    service: String,
}

impl KeyringStore {
    pub fn new(service: impl Into<String>) -> Self {
        Self {
            service: service.into(),
        }
    }

    fn entry(&self, key: &str) -> Result<keyring::Entry, SessionError> {
        keyring::Entry::new(&self.service, key).map_err(keychain)
    }
}

impl Default for KeyringStore {
    fn default() -> Self {
        Self::new("windesheim-mcp-v2")
    }
}

fn keychain(e: keyring::Error) -> SessionError {
    SessionError::Keychain(e.to_string())
}

impl SecretStore for KeyringStore {
    fn get(&self, key: &str) -> Result<Option<Vec<u8>>, SessionError> {
        match self.entry(key)?.get_secret() {
            Ok(v) => Ok(Some(v)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(keychain(e)),
        }
    }

    fn set(&self, key: &str, value: &[u8]) -> Result<(), SessionError> {
        self.entry(key)?.set_secret(value).map_err(keychain)
    }

    fn delete(&self, key: &str) -> Result<(), SessionError> {
        match self.entry(key)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(keychain(e)),
        }
    }
}

/// In-memory store for tests.
#[derive(Default)]
pub struct MemoryStore(Mutex<HashMap<String, Vec<u8>>>);

impl SecretStore for MemoryStore {
    fn get(&self, key: &str) -> Result<Option<Vec<u8>>, SessionError> {
        Ok(self
            .0
            .lock()
            .map_err(|e| SessionError::Keychain(e.to_string()))?
            .get(key)
            .cloned())
    }

    fn set(&self, key: &str, value: &[u8]) -> Result<(), SessionError> {
        self.0
            .lock()
            .map_err(|e| SessionError::Keychain(e.to_string()))?
            .insert(key.into(), value.to_vec());
        Ok(())
    }

    fn delete(&self, key: &str) -> Result<(), SessionError> {
        self.0
            .lock()
            .map_err(|e| SessionError::Keychain(e.to_string()))?
            .remove(key);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_store_delegates() {
        let store: std::sync::Arc<dyn SecretStore> = std::sync::Arc::new(MemoryStore::default());
        store.set("k", b"v").unwrap();
        assert_eq!(store.get("k").unwrap(), Some(b"v".to_vec()));
        store.delete("k").unwrap();
        assert_eq!(store.get("k").unwrap(), None);
    }
}
