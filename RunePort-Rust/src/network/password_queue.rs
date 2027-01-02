use crate::{models::Verifier, security};
use iroh::EndpointId;
use parking_lot::Mutex;
use std::{collections::VecDeque, sync::Arc, time::Duration};
use tokio::{
    sync::{Notify, Semaphore},
    time::{Instant, sleep_until},
};
use zeroize::Zeroizing;

const WINDOW: Duration = Duration::from_secs(60);
const MAX_FAILURES: usize = 6;
const COOLDOWN: Duration = Duration::from_secs(10);

#[derive(Default)]
struct Window {
    failed: VecDeque<(Instant, EndpointId)>,
    running: usize,
    cooldown: Option<Instant>,
}

enum Admission {
    Blocked,
    Wait,
    Delay(Instant),
    Ready,
}

impl Window {
    fn admit(&mut self, peer: EndpointId) -> Admission {
        self.failed.retain(|(at, _)| at.elapsed() < WINDOW);
        if self.failed.iter().filter(|(_, id)| *id == peer).count() >= MAX_FAILURES {
            return Admission::Blocked;
        }
        // Even fresh identities cannot restore the normal verification rate.
        // After a burst, serialize checks and pace further failures, while
        // still accepting correct passwords from other players.
        if let Some(at) = self.cooldown.filter(|at| *at > Instant::now()) {
            return Admission::Delay(at);
        }
        if self.running > 0 && self.failed.len() + self.running >= MAX_FAILURES {
            return Admission::Wait;
        }
        self.running += 1;
        Admission::Ready
    }

    fn finish(&mut self, peer: EndpointId, ok: bool) {
        self.running -= 1;
        if !ok {
            self.failed.retain(|(at, _)| at.elapsed() < WINDOW);
            self.failed.push_back((Instant::now(), peer));
            if self.failed.len() > MAX_FAILURES {
                self.cooldown = Some(Instant::now() + COOLDOWN);
            }
        }
    }
}
pub struct Queue {
    slots: Arc<Semaphore>,
    window: Arc<Mutex<Window>>,
    completed: Arc<Notify>,
}
impl Default for Queue {
    fn default() -> Self {
        Self {
            slots: Arc::new(Semaphore::new(2)),
            window: Default::default(),
            completed: Default::default(),
        }
    }
}
impl Queue {
    // The accept loop caps pending handshakes at 12. Tokio admits waiters in FIFO order.
    pub async fn check(
        &self,
        peer: EndpointId,
        password: Zeroizing<String>,
        v: Verifier,
    ) -> Option<bool> {
        let permit = self.slots.clone().acquire_owned().await.ok()?;
        let window = self.window.clone();
        let completed = self.completed.clone();
        loop {
            let notified = completed.notified();
            let admission = window.lock().admit(peer);
            match admission {
                Admission::Blocked => return None,
                Admission::Ready => break,
                Admission::Wait => notified.await,
                Admission::Delay(at) => sleep_until(at).await,
            }
        }
        tokio::task::spawn_blocking(move || {
            let _permit = permit;
            let ok = security::verify(&password, &v).unwrap_or(false);
            window.lock().finish(peer, ok);
            completed.notify_waiters();
            ok
        })
        .await
        .ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test(start_paused = true)]
    async fn changing_identity_does_not_remove_global_backoff() {
        let mut window = Window::default();
        let peer = || iroh::SecretKey::generate().public();
        for _ in 0..=MAX_FAILURES {
            let id = peer();
            assert!(matches!(window.admit(id), Admission::Ready));
            window.finish(id, false);
        }
        assert!(matches!(window.admit(peer()), Admission::Delay(_)));
        tokio::time::advance(COOLDOWN).await;
        let other = peer();
        assert!(matches!(window.admit(other), Admission::Ready));
        assert!(matches!(window.admit(peer()), Admission::Wait));
        window.finish(other, true);
        assert!(matches!(window.admit(peer()), Admission::Ready));
    }
}
