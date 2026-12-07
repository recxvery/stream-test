use std::sync::Arc;

use bytes::Bytes;
use tracing::{debug, error, info};

use crate::domain::{DomainError, Service};
use crate::hub::{Frame, Hub};

/// Per-TCP-connection publishing state. A fresh instance (and fresh session id)
/// is created for every accepted connection, matching the Go `Session`.
pub struct Session {
    service: Arc<Service>,
    hub: Arc<Hub>,
    session_id: String,
    stream_key: Option<String>,
}

impl Session {
    pub fn new(service: Arc<Service>, hub: Arc<Hub>, session_id: String) -> Self {
        Self {
            service,
            hub,
            session_id,
            stream_key: None,
        }
    }

    pub fn session_id(&self) -> &str {
        &self.session_id
    }

    pub fn stream_key(&self) -> Option<&str> {
        self.stream_key.as_deref()
    }

    pub fn on_publish(&mut self, key: &str) -> Result<(), DomainError> {
        self.service.publish(key, &self.session_id)?;
        self.stream_key = Some(key.to_string());
        self.hub.get_or_create(key);
        info!(key, session_id = %self.session_id, "publish");
        Ok(())
    }

    pub fn on_finish(&mut self, key: &str) {
        if self.stream_key.as_deref() != Some(key) {
            return;
        }

        info!(key, session_id = %self.session_id, "stream finished");
        self.stream_key = None;
        if let Err(err) = self.service.unpublish(key, &self.session_id) {
            error!(key, session_id = %self.session_id, error = %err, "unpublish failed");
        }
    }

    pub fn on_finish_current(&mut self) {
        if let Some(key) = self.stream_key.clone() {
            self.on_finish(&key);
        }
    }

    pub fn on_audio(&self, timestamp: u32, data: Bytes) {
        let Some(key) = self.stream_key.as_deref() else {
            return;
        };
        debug!(key, session_id = %self.session_id, bytes = data.len(), kind = 8, "frame");
        self.hub
            .get_or_create(key)
            .broadcast(Frame::new(timestamp, 8, data));
    }

    pub fn on_video(&self, timestamp: u32, data: Bytes) {
        let Some(key) = self.stream_key.as_deref() else {
            return;
        };
        debug!(key, session_id = %self.session_id, bytes = data.len(), kind = 9, "frame");
        self.hub
            .get_or_create(key)
            .broadcast(Frame::new(timestamp, 9, data));
    }

    pub fn on_disconnect(&mut self) {
        let Some(key) = self.stream_key.take() else {
            return;
        };

        info!(key, session_id = %self.session_id, reason = "connection lost", "connection closed");
        if let Err(err) = self.service.disconnect(&key, &self.session_id) {
            debug!(key, session_id = %self.session_id, error = %err, "disconnect failed");
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.on_disconnect();
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::domain::Status;
    use crate::repository::Memory;

    fn setup() -> (Arc<Service>, Arc<Hub>, Session) {
        let service = Arc::new(Service::new(
            Arc::new(Memory::new()),
            Duration::from_secs(30),
        ));
        let hub = Arc::new(Hub::new());
        let session = Session::new(Arc::clone(&service), Arc::clone(&hub), "sess-1".into());
        (service, hub, session)
    }

    #[tokio::test]
    async fn publish_creates_live_stream_and_room() {
        let (service, hub, mut session) = setup();
        session.on_publish("key").unwrap();

        assert_eq!(service.get("key").unwrap().unwrap().status, Status::Live);
        assert!(hub.get("key").is_some());
    }

    #[tokio::test]
    async fn frames_are_broadcast_to_room() {
        let (_service, hub, mut session) = setup();
        session.on_publish("key").unwrap();
        session.on_video(0, Bytes::from_static(&[0x17, 0x00, 1]));

        let room = hub.get("key").unwrap();
        assert_eq!(room.subscriber_count(), 0);

        let mut sub = room.subscribe();
        session.on_audio(10, Bytes::from_static(&[0xAF, 0x00, 2]));
        let frame = sub.receiver.try_recv().unwrap();
        assert_eq!(frame.kind, 8);
        assert_eq!(frame.timestamp, 10);
    }

    #[tokio::test]
    async fn graceful_finish_does_not_interrupt_on_drop() {
        let (service, _hub, mut session) = setup();
        session.on_publish("key").unwrap();
        session.on_finish("key");
        drop(session);

        assert_eq!(service.get("key").unwrap().unwrap().status, Status::Offline);
    }
}
