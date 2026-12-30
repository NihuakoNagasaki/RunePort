use runeport::network::reconnect::*;
use tokio::{
    sync::Notify,
    time::{Duration, Instant, advance},
};
#[tokio::test(start_paused = true)]
async fn bounded_backoff() {
    let start = Instant::now();
    let wake = Notify::new();
    let mut retry = Retry::default();
    for delay in [1, 2, 5, 10, 15, 15] {
        retry.schedule();
        assert_eq!(
            retry.next.unwrap() - Instant::now(),
            Duration::from_secs(delay)
        );
        assert!(retry.wait(&wake).await);
    }
    assert_eq!(retry.expires - start, Duration::from_secs(300));
    retry.schedule();
    let now = Instant::now();
    wake.notify_one();
    assert!(retry.wait(&wake).await);
    assert_eq!(now, Instant::now());
    advance(Duration::from_secs(300)).await;
    retry.schedule();
    assert!(!retry.wait(&wake).await);
}
