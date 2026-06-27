use ruffle_core::backend::storage::StorageBackend;
use std::collections::HashMap;

pub struct MemoryStorageBackend {
    data: HashMap<String, Vec<u8>>,
}

impl MemoryStorageBackend {
    pub fn new() -> Self {
        Self {
            data: HashMap::new(),
        }
    }
}

impl StorageBackend for MemoryStorageBackend {
    fn get(&self, name: &str) -> Option<Vec<u8>> {
        self.data.get(name).cloned()
    }

    fn put(&mut self, name: &str, value: &[u8]) -> bool {
        self.data.insert(name.to_string(), value.to_vec());
        true
    }

    fn remove_key(&mut self, name: &str) {
        self.data.remove(name);
    }
}
