use std::collections::HashMap;
use std::sync::RwLock;

use crate::domain::{DomainError, Stream, StreamRepository};

/// In-memory repository. Values are cloned on both `get` and `save`, matching
/// the copy semantics of the Go implementation.
#[derive(Debug, Default)]
pub struct Memory {
    data: RwLock<HashMap<String, Stream>>,
}

impl Memory {
    pub fn new() -> Self {
        Self::default()
    }
}

impl StreamRepository for Memory {
    fn get(&self, key: &str) -> Result<Option<Stream>, DomainError> {
        let data = self.data.read().unwrap_or_else(|e| e.into_inner());
        Ok(data.get(key).cloned())
    }

    fn save(&self, stream: &Stream) -> Result<(), DomainError> {
        if stream.key.is_empty() {
            return Err(DomainError::InvalidStream);
        }

        let mut data = self.data.write().unwrap_or_else(|e| e.into_inner());
        data.insert(stream.key.clone(), stream.clone());
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saves_and_returns_copies() {
        let repo = Memory::new();
        let stream = Stream::new("key");
        repo.save(&stream).unwrap();

        let mut first = repo.get("key").unwrap().unwrap();
        assert_eq!(first.status, crate::domain::Status::Offline);

        first.key = "changed".to_string();
        let second = repo.get("key").unwrap().unwrap();
        assert_eq!(second.key, "key");
    }

    #[test]
    fn missing_key_is_none() {
        let repo = Memory::new();
        assert!(repo.get("missing").unwrap().is_none());
    }

    #[test]
    fn rejects_empty_key() {
        let repo = Memory::new();
        let mut stream = Stream::new("key");
        stream.key.clear();
        assert_eq!(repo.save(&stream).unwrap_err(), DomainError::InvalidStream);
    }
}
