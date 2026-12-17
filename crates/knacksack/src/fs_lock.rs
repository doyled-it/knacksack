use std::fs::File;

/// An advisory file lock that explicitly unlocks when dropped.
#[derive(Debug)]
pub(crate) struct FileLock(File);

impl FileLock {
    /// Wrap a file immediately after acquiring its lock.
    pub(crate) fn from_locked(file: File) -> Self {
        Self(file)
    }

    pub(crate) fn file(&self) -> &File {
        &self.0
    }
}

impl Drop for FileLock {
    fn drop(&mut self) {
        // A forked child may keep the open file description alive. Unlock
        // explicitly so the lock ends even while another descriptor is open.
        let _ = self.0.unlock();
    }
}

#[cfg(all(test, unix))]
pub(crate) fn spawn_lock_holder(file: &File) -> std::process::Child {
    use std::process::{Command, Stdio};

    // Pass the same open file description through stdout. The child keeps it
    // open until wait closes the piped stdin.
    Command::new("cat")
        .env_clear()
        .stdin(Stdio::piped())
        .stdout(file.try_clone().unwrap())
        .spawn()
        .unwrap()
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::fs::{OpenOptions, TryLockError};

    #[test]
    fn drop_unlocks_while_a_child_holds_the_descriptor() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("test.lock");
        let file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .unwrap();
        file.lock().unwrap();
        let guard = FileLock::from_locked(file);
        let contender = OpenOptions::new().write(true).open(path).unwrap();
        assert!(matches!(
            contender.try_lock(),
            Err(TryLockError::WouldBlock)
        ));
        let mut child = spawn_lock_holder(guard.file());

        drop(guard);

        let reacquired = contender.try_lock();
        assert!(child.wait().unwrap().success());
        reacquired.unwrap();
        contender.unlock().unwrap();
    }
}
