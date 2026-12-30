use tokio::sync::Notify;
use tokio::time::{Duration, Instant, sleep_until};
pub const LIMIT: Duration = Duration::from_secs(300);
pub fn delay(attempt: usize) -> Duration {
    Duration::from_secs([1, 2, 5, 10, 15][attempt.min(4)])
}
#[derive(Clone, Copy, Debug)]
pub struct Retry {
    pub expires: Instant,
    pub next: Option<Instant>,
    pub attempt: usize,
}
impl Default for Retry {
    fn default() -> Self {
        Self {
            expires: Instant::now() + LIMIT,
            next: None,
            attempt: 0,
        }
    }
}
impl Retry {
    pub fn schedule(&mut self) {
        self.next = Some((Instant::now() + delay(self.attempt)).min(self.expires));
    }
    pub async fn wait(&mut self, wake: &Notify) -> bool {
        if let Some(at) = self.next.take() {
            tokio::select! {_=wake.notified()=>{},_=sleep_until(at)=>{}}
        }
        self.attempt += 1;
        Instant::now() < self.expires
    }
}
