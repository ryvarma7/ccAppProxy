use std::collections::HashMap;
use std::fmt;
use std::sync::{Arc, Mutex};

use crate::error::AppError;

const SERVICE: &str = "CcAppProxy";

fn target(profile_id: &str) -> String {
    format!("{SERVICE}:{profile_id}")
}

#[derive(Clone)]
enum Backend {
    Keyring,
    Memory(Arc<Mutex<HashMap<String, String>>>),
}

impl fmt::Debug for Backend {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Backend::Keyring => f.write_str("Keyring"),
            Backend::Memory(map) => {
                let len = map.lock().map(|m| m.len()).unwrap_or(0);
                write!(f, "Memory({len} entries, redacted)")
            }
        }
    }
}

#[derive(Clone)]
pub struct SecretStore {
    backend: Backend,
}

impl fmt::Debug for SecretStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SecretStore")
            .field("backend", &self.backend)
            .finish()
    }
}

impl SecretStore {
    pub fn new() -> Self {
        SecretStore {
            backend: Backend::Keyring,
        }
    }

    pub fn new_in_memory() -> Self {
        SecretStore {
            backend: Backend::Memory(Arc::new(Mutex::new(HashMap::new()))),
        }
    }

    fn entry(&self, profile_id: &str) -> Result<keyring::Entry, AppError> {
        keyring::Entry::new_with_target(&target(profile_id), SERVICE, profile_id)
            .map_err(|e| AppError::Secret(e.to_string()))
    }

    pub fn set(&self, profile_id: &str, key: &str) -> Result<(), AppError> {
        match &self.backend {
            Backend::Keyring => self
                .entry(profile_id)?
                .set_password(key)
                .map_err(|e| AppError::Secret(e.to_string())),
            Backend::Memory(map) => {
                map.lock()
                    .map_err(|_| AppError::Secret("secret lock poisoned".into()))?
                    .insert(target(profile_id), key.to_string());
                Ok(())
            }
        }
    }

    pub fn get(&self, profile_id: &str) -> Result<Option<String>, AppError> {
        match &self.backend {
            Backend::Keyring => match self.entry(profile_id)?.get_password() {
                Ok(value) => Ok(Some(value)),
                Err(keyring::Error::NoEntry) => Ok(None),
                Err(e) => Err(AppError::Secret(e.to_string())),
            },
            Backend::Memory(map) => Ok(map
                .lock()
                .map_err(|_| AppError::Secret("secret lock poisoned".into()))?
                .get(&target(profile_id))
                .cloned()),
        }
    }

    pub fn delete(&self, profile_id: &str) -> Result<(), AppError> {
        match &self.backend {
            Backend::Keyring => match self.entry(profile_id)?.delete_credential() {
                Ok(()) => Ok(()),
                Err(keyring::Error::NoEntry) => Ok(()),
                Err(e) => Err(AppError::Secret(e.to_string())),
            },
            Backend::Memory(map) => {
                map.lock()
                    .map_err(|_| AppError::Secret("secret lock poisoned".into()))?
                    .remove(&target(profile_id));
                Ok(())
            }
        }
    }
}

impl Default for SecretStore {
    fn default() -> Self {
        Self::new()
    }
}
