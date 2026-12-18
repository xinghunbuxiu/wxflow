//! Serializes UI automation per official WeChat process.
//!
//! A process lock is deliberately narrower than a global desktop lock: separate
//! logged-in WeChat instances may be inspected independently, while two sends
//! must never compete for focus inside the same instance. This module performs
//! no UI actions and does not inspect message content.

use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, Mutex},
};
use tokio::sync::{Mutex as AsyncMutex, OwnedMutexGuard};

#[derive(Default)]
pub struct WeChatProcessLockRegistry {
    locks: Mutex<HashMap<u32, Arc<AsyncMutex<()>>>>,
}

impl WeChatProcessLockRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// Acquire exclusive UI access for one exact WeChat PID.
    ///
    /// The PID must be present in the exact-name process inventory both before
    /// and after waiting for the lock. This prevents stale PID reuse from
    /// authorizing an operation against an unrelated process.
    pub async fn acquire(&self, process_id: u32) -> Result<OwnedMutexGuard<()>, String> {
        let active = crate::wechat_accessibility::wechat_process_ids()?;
        let active_set: HashSet<u32> = active.iter().copied().collect();
        if !active_set.contains(&process_id) {
            return Err("目标进程不是当前检测到的官方 WeChat / Weixin 进程".to_owned());
        }

        let lock = {
            let mut locks = self.locks.lock()
                .map_err(|_| "微信进程 UI 锁状态不可用".to_owned())?;
            locks.retain(|pid, _| active_set.contains(pid));
            locks.entry(process_id)
                .or_insert_with(|| Arc::new(AsyncMutex::new(())))
                .clone()
        };

        let guard = lock.lock_owned().await;
        let still_active = crate::wechat_accessibility::wechat_process_ids()?;
        if !still_active.contains(&process_id) {
            drop(guard);
            return Err("等待 UI 锁期间目标微信进程已退出".to_owned());
        }
        Ok(guard)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registry_starts_without_pre_authorized_processes() {
        let registry = WeChatProcessLockRegistry::new();
        assert!(registry.locks.lock().unwrap().is_empty());
    }
}
