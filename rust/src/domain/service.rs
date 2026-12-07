use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use tokio::task::JoinHandle;
use tracing::{debug, info};

use super::stream::{DomainError, Status, Stream, StreamRepository};

/// Shared, short-lived critical section. The Go version uses one `sync.Mutex`
/// for every key plus a map of `time.Timer`; here the same map holds Tokio task
/// handles that play the role of `time.AfterFunc`.
#[derive(Debug, Default)]
pub struct ServiceState {
    timers: HashMap<String, JoinHandle<()>>,
}

pub struct Service {
    repo: Arc<dyn StreamRepository>,
    state: Arc<Mutex<ServiceState>>,
    grace: Duration,
}

impl Service {
    pub fn new(repo: Arc<dyn StreamRepository>, grace: Duration) -> Self {
        Self {
            repo,
            state: Arc::new(Mutex::new(ServiceState::default())),
            grace,
        }
    }

    fn lock_state(&self) -> MutexGuard<'_, ServiceState> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Called after a successful `publish`. A new session always takes over the
    /// key, and any pending grace timer is cancelled.
    pub fn publish(&self, key: &str, session_id: &str) -> Result<(), DomainError> {
        let mut state = self.lock_state();

        let mut stream = self.repo.get(key)?.unwrap_or_else(|| Stream::new(key));
        stream.session_id = session_id.to_string();
        stream.set_live();
        self.repo.save(&stream)?;

        if let Some(timer) = state.timers.remove(key) {
            timer.abort();
        }

        info!(key, session_id, "stream live");
        Ok(())
    }

    /// Called on an abnormal connection end (EOF, reset, read timeout).
    pub fn disconnect(&self, key: &str, session_id: &str) -> Result<(), DomainError> {
        let mut state = self.lock_state();

        let Some(mut stream) = self.repo.get(key)? else {
            return Err(DomainError::StreamNotFound);
        };

        if stream.session_id != session_id {
            debug!(
                key,
                got = session_id,
                want = stream.session_id,
                "disconnect ignored"
            );
            return Ok(());
        }

        if stream.status != Status::Live {
            return Ok(());
        }

        stream.set_interrupted()?;
        self.repo.save(&stream)?;
        info!(
            key,
            session_id,
            reason = "connection lost",
            "stream interrupted"
        );

        if let Some(old) = state.timers.remove(key) {
            old.abort();
        }

        let timer = spawn_grace_timer(
            Arc::clone(&self.repo),
            Arc::clone(&self.state),
            key.to_string(),
            session_id.to_string(),
            tokio::time::Instant::now() + self.grace,
        );
        state.timers.insert(key.to_string(), timer);

        Ok(())
    }

    /// Only for a graceful stop (`deleteStream` / `FCUnpublish`). A stale
    /// session cannot stop the current publisher.
    pub fn unpublish(&self, key: &str, session_id: &str) -> Result<(), DomainError> {
        let mut state = self.lock_state();

        let Some(mut stream) = self.repo.get(key)? else {
            return Err(DomainError::StreamNotFound);
        };

        if !stream.session_id.is_empty() && stream.session_id != session_id {
            info!(key, got = session_id, "unpublish ignored, session mismatch");
            return Ok(());
        }

        if let Some(timer) = state.timers.remove(key) {
            timer.abort();
        }

        stream.session_id.clear();
        stream.set_offline();
        self.repo.save(&stream)?;

        info!(key, reason = "graceful", "stream offline");
        Ok(())
    }

    pub fn get(&self, key: &str) -> Result<Option<Stream>, DomainError> {
        self.repo.get(key)
    }
}

fn spawn_grace_timer(
    repo: Arc<dyn StreamRepository>,
    state: Arc<Mutex<ServiceState>>,
    key: String,
    session_id: String,
    deadline: tokio::time::Instant,
) -> JoinHandle<()> {
    tokio::spawn(async move {
        tokio::time::sleep_until(deadline).await;

        let mut state = state.lock().unwrap_or_else(|e| e.into_inner());

        let Ok(Some(mut stream)) = repo.get(&key) else {
            return;
        };

        // Reconnected, took over, or gracefully stopped while we slept.
        if stream.session_id != session_id || stream.status != Status::Interrupted {
            return;
        }

        stream.set_offline();
        if let Err(err) = repo.save(&stream) {
            tracing::warn!(key, error = %err, "failed to persist offline state after grace");
            return;
        }

        state.timers.remove(&key);
        info!(key, session_id, "stream offline after grace");
    })
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::repository::Memory;

    fn service(grace: Duration) -> Service {
        Service::new(Arc::new(Memory::new()), grace)
    }

    async fn settle() {
        for _ in 0..10 {
            tokio::task::yield_now().await;
        }
    }

    #[tokio::test(start_paused = true)]
    async fn publish_disconnect_and_reconnect() {
        let svc = service(Duration::from_millis(50));

        svc.publish("test", "sess1").unwrap();
        let stream = svc.get("test").unwrap().unwrap();
        assert_eq!(stream.status, Status::Live);
        assert_eq!(stream.session_id, "sess1");
        assert_eq!(stream.message, crate::domain::stream::MSG_LIVE);

        svc.disconnect("test", "sess1").unwrap();
        let stream = svc.get("test").unwrap().unwrap();
        assert_eq!(stream.status, Status::Interrupted);
        assert_eq!(stream.message, crate::domain::stream::MSG_INTERRUPTED);

        svc.publish("test", "sess2").unwrap();
        let stream = svc.get("test").unwrap().unwrap();
        assert_eq!(stream.status, Status::Live);
        assert_eq!(stream.session_id, "sess2");

        // Old session disconnecting must not touch the new one.
        svc.disconnect("test", "sess1").unwrap();
        assert_eq!(svc.get("test").unwrap().unwrap().status, Status::Live);

        tokio::time::advance(Duration::from_millis(100)).await;
        tokio::task::yield_now().await;

        let stream = svc.get("test").unwrap().unwrap();
        assert_eq!(stream.status, Status::Live);
        assert_eq!(stream.session_id, "sess2");
    }

    #[tokio::test(start_paused = true)]
    async fn grace_timer_sets_offline() {
        let svc = service(Duration::from_millis(30));

        svc.publish("grace", "s1").unwrap();
        svc.disconnect("grace", "s1").unwrap();

        let stream = svc.get("grace").unwrap().unwrap();
        assert_eq!(stream.status, Status::Interrupted);

        tokio::time::advance(Duration::from_millis(31)).await;
        settle().await;

        let stream = svc.get("grace").unwrap().unwrap();
        assert_eq!(stream.status, Status::Offline);
        assert_eq!(stream.message, crate::domain::stream::MSG_OFFLINE);
    }

    #[tokio::test(start_paused = true)]
    async fn unpublish_then_disconnect() {
        let svc = service(Duration::from_secs(1));

        svc.publish("end", "s1").unwrap();
        svc.unpublish("end", "s1").unwrap();

        let stream = svc.get("end").unwrap().unwrap();
        assert_eq!(stream.status, Status::Offline);
        assert_eq!(stream.message, crate::domain::stream::MSG_OFFLINE);
        assert!(stream.session_id.is_empty());

        svc.disconnect("end", "s1").unwrap();
        assert_eq!(svc.get("end").unwrap().unwrap().status, Status::Offline);
    }

    #[tokio::test(start_paused = true)]
    async fn takeover_while_live() {
        let svc = service(Duration::from_secs(1));

        svc.publish("take", "A").unwrap();
        svc.publish("take", "B").unwrap();
        svc.disconnect("take", "A").unwrap();

        let stream = svc.get("take").unwrap().unwrap();
        assert_eq!(stream.status, Status::Live);
        assert_eq!(stream.session_id, "B");
    }

    #[tokio::test(start_paused = true)]
    async fn stale_unpublish_is_ignored() {
        let svc = service(Duration::from_secs(1));

        svc.publish("k", "A").unwrap();
        svc.publish("k", "B").unwrap();
        svc.unpublish("k", "A").unwrap();

        let stream = svc.get("k").unwrap().unwrap();
        assert_eq!(stream.status, Status::Live);
        assert_eq!(stream.session_id, "B");
    }

    #[tokio::test(start_paused = true)]
    async fn reconnect_cancels_pending_grace_timer() {
        let svc = service(Duration::from_millis(20));

        svc.publish("re", "A").unwrap();
        svc.disconnect("re", "A").unwrap();
        svc.publish("re", "B").unwrap();

        tokio::time::advance(Duration::from_millis(40)).await;
        settle().await;

        let stream = svc.get("re").unwrap().unwrap();
        assert_eq!(stream.status, Status::Live);
        assert_eq!(stream.session_id, "B");
    }

    #[test]
    fn interrupt_requires_live_status() {
        let mut stream = Stream::new("x");
        assert_eq!(
            stream.set_interrupted().unwrap_err(),
            DomainError::InvalidTransition
        );
    }
}
