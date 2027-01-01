pub mod assessment;
pub mod contract;
pub mod discovery;
pub mod local;
pub mod pager;
pub mod quint;
pub mod readiness;

use rustix::fs::{FlockOperation, flock};
use std::fs::File;

#[derive(Debug)]
struct PatrolLock(File);

impl PatrolLock {
    fn try_acquire(file: File) -> rustix::io::Result<Self> {
        flock(&file, FlockOperation::NonBlockingLockExclusive)?;
        Ok(Self(file))
    }
}

impl Drop for PatrolLock {
    fn drop(&mut self) {
        // 並行起動した子プロセスに一時的に複製された記述子の close を待たない。
        let _ = flock(&self.0, FlockOperation::Unlock);
    }
}
