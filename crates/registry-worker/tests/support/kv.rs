use registry_worker::state::{KvBackend, KvError};
use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
};

#[derive(Default)]
pub struct MemoryKv {
    pub records: RefCell<BTreeMap<String, String>>,
    pub batches: Cell<usize>,
    pub fail_hold_list: Cell<bool>,
}

impl KvBackend for &MemoryKv {
    async fn get(&self, key: &str) -> Result<Option<String>, KvError> {
        Ok(self.records.borrow().get(key).cloned())
    }

    async fn put(&self, key: &str, value: String) -> Result<(), KvError> {
        self.records.borrow_mut().insert(key.into(), value);
        Ok(())
    }

    async fn put_many(&self, values: BTreeMap<String, String>) -> Result<(), KvError> {
        self.batches.set(self.batches.get() + 1);
        self.records.borrow_mut().extend(values);
        Ok(())
    }

    async fn delete(&self, key: &str) -> Result<(), KvError> {
        self.records.borrow_mut().remove(key);
        Ok(())
    }

    async fn list(&self, prefix: &str) -> Result<BTreeMap<String, String>, KvError> {
        if prefix == "hold/" && self.fail_hold_list.get() {
            return Err(KvError::Unavailable);
        }
        Ok(self
            .records
            .borrow()
            .iter()
            .filter(|(key, _)| key.starts_with(prefix))
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect())
    }
}
