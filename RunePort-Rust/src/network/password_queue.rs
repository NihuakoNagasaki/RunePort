use crate::{models::Verifier, security};
use parking_lot::Mutex;
use std::{collections::VecDeque, sync::Arc, time::Duration};
use tokio::{sync::Semaphore, time::Instant};
use zeroize::Zeroizing;
#[derive(Default)]
struct Window {
    failed: VecDeque<Instant>,
    running: usize,
}
pub struct Queue {
    slots: Arc<Semaphore>,
    window: Arc<Mutex<Window>>,
}
impl Default for Queue {
    fn default() -> Self {
        Self {
            slots: Arc::new(Semaphore::new(2)),
            window: Default::default(),
        }
    }
}
impl Queue {
    // The accept loop caps pending handshakes at 12. Tokio admits waiters in FIFO order.
    pub async fn check(&self, password: String, v: Verifier) -> Option<bool> {
        let password = Zeroizing::new(password);
        let first = self.slots.clone().acquire_owned().await.ok()?;
        let window = self.window.clone();
        loop {
            {
                let mut w = window.lock();
                w.failed.retain(|at| at.elapsed() < Duration::from_secs(60));
                if w.failed.len() >= 6 {
                    return None;
                }
                if w.failed.len() + w.running < 6 {
                    w.running += 1;
                    break;
                }
            }
            // There is one check in flight with five past failures. Wait for its verdict.
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        tokio::task::spawn_blocking(move || {
            let _permit = first;
            let ok = security::verify(&password, &v).unwrap_or(false);
            let mut w = window.lock();
            w.running -= 1;
            if !ok {
                w.failed.push_back(Instant::now());
            }
            ok
        })
        .await
        .ok()
    }
}
