use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};

use bytes::Bytes;
use tokio::sync::mpsc;

pub mod flv;

pub const SUBSCRIBER_QUEUE_CAPACITY: usize = 256;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    pub timestamp: u32,
    pub kind: u8,
    pub data: Bytes,
}

impl Frame {
    pub fn new(timestamp: u32, kind: u8, data: impl Into<Bytes>) -> Self {
        Self {
            timestamp,
            kind,
            data: data.into(),
        }
    }
}

pub fn is_aac_sequence_header(data: &[u8]) -> bool {
    data.len() >= 2 && (data[0] >> 4) == 10 && data[1] == 0
}

pub fn is_avc_sequence_header(data: &[u8]) -> bool {
    data.len() >= 2 && data[0] == 0x17 && data[1] == 0
}

pub fn is_video_keyframe(data: &[u8]) -> bool {
    data.len() >= 2 && data[0] == 0x17 && data[1] == 1
}

#[derive(Debug, Default)]
struct RoomInner {
    subscribers: HashMap<u64, mpsc::Sender<Frame>>,
    next_subscriber_id: u64,
    audio_seq: Option<Bytes>,
    video_seq: Option<Bytes>,
}

/// One room per stream key. Subscribing and taking the sequence-header snapshot
/// happen under the same lock, exactly like `Room.Subscribe` + `SeqHeaders`
/// combined into one critical section.
#[derive(Debug, Default)]
pub struct Room {
    inner: Mutex<RoomInner>,
}

pub struct Subscription {
    pub id: u64,
    pub receiver: mpsc::Receiver<Frame>,
    pub audio_seq: Option<Bytes>,
    pub video_seq: Option<Bytes>,
}

impl Room {
    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> MutexGuard<'_, RoomInner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn subscribe(&self) -> Subscription {
        let mut inner = self.lock();
        let id = inner.next_subscriber_id;
        inner.next_subscriber_id += 1;

        let (sender, receiver) = mpsc::channel(SUBSCRIBER_QUEUE_CAPACITY);
        inner.subscribers.insert(id, sender);

        Subscription {
            id,
            receiver,
            audio_seq: inner.audio_seq.clone(),
            video_seq: inner.video_seq.clone(),
        }
    }

    pub fn unsubscribe(&self, id: u64) {
        let mut inner = self.lock();
        inner.subscribers.remove(&id);
    }

    /// Never blocks on a slow viewer: if their queue is full the frame is
    /// dropped for that subscriber only.
    pub fn broadcast(&self, frame: Frame) {
        let mut inner = self.lock();

        if frame.kind == 8 && inner.audio_seq.is_none() && is_aac_sequence_header(&frame.data) {
            inner.audio_seq = Some(frame.data.clone());
        }
        if frame.kind == 9 && inner.video_seq.is_none() && is_avc_sequence_header(&frame.data) {
            inner.video_seq = Some(frame.data.clone());
        }

        inner.subscribers.retain(|_, sender| {
            match sender.try_send(frame.clone()) {
                Ok(()) => true,
                // Slow viewer: keep it subscribed, just skip this frame.
                Err(mpsc::error::TrySendError::Full(_)) => true,
                Err(mpsc::error::TrySendError::Closed(_)) => false,
            }
        });
    }

    #[cfg(test)]
    pub fn subscriber_count(&self) -> usize {
        self.lock().subscribers.len()
    }
}

#[derive(Debug, Default)]
pub struct Hub {
    rooms: Mutex<HashMap<String, Arc<Room>>>,
}

impl Hub {
    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> MutexGuard<'_, HashMap<String, Arc<Room>>> {
        self.rooms.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn get_or_create(&self, key: &str) -> Arc<Room> {
        let mut rooms = self.lock();
        if let Some(room) = rooms.get(key) {
            return Arc::clone(room);
        }

        let room = Arc::new(Room::new());
        rooms.insert(key.to_string(), Arc::clone(&room));
        room
    }

    pub fn get(&self, key: &str) -> Option<Arc<Room>> {
        self.lock().get(key).cloned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn caches_only_sequence_headers() {
        let room = Room::new();

        room.broadcast(Frame::new(0, 9, vec![0x27, 0x01, 1, 2]));
        room.broadcast(Frame::new(0, 8, vec![0xAF, 0x01, 3]));
        assert!(room.lock().audio_seq.is_none());
        assert!(room.lock().video_seq.is_none());

        room.broadcast(Frame::new(0, 9, vec![0x17, 0x00, 9, 9]));
        room.broadcast(Frame::new(0, 8, vec![0xAF, 0x00, 7]));
        assert_eq!(room.lock().audio_seq.as_deref(), Some(&[0xAF, 0x00, 7][..]));
        assert_eq!(
            room.lock().video_seq.as_deref(),
            Some(&[0x17, 0x00, 9, 9][..])
        );

        // The first sequence header wins.
        room.broadcast(Frame::new(0, 9, vec![0x17, 0x00, 1]));
        assert_eq!(
            room.lock().video_seq.as_deref(),
            Some(&[0x17, 0x00, 9, 9][..])
        );
    }

    #[tokio::test]
    async fn subscribe_snapshots_headers_and_registers_atomically() {
        let room = Room::new();
        room.broadcast(Frame::new(0, 9, vec![0x17, 0x00, 1]));
        room.broadcast(Frame::new(0, 8, vec![0xAF, 0x00, 2]));

        let mut sub = room.subscribe();
        assert_eq!(sub.video_seq.as_deref(), Some(&[0x17, 0x00, 1][..]));
        assert_eq!(sub.audio_seq.as_deref(), Some(&[0xAF, 0x00, 2][..]));

        room.broadcast(Frame::new(0, 9, vec![0x17, 0x01, 3]));
        let frame = sub.receiver.recv().await.unwrap();
        assert_eq!(frame.data.as_ref(), &[0x17, 0x01, 3]);
    }

    #[tokio::test]
    async fn full_queue_drops_frames_without_blocking() {
        let room = Room::new();
        let mut sub = room.subscribe();

        for i in 0..(SUBSCRIBER_QUEUE_CAPACITY + 10) {
            room.broadcast(Frame::new(i as u32, 8, vec![i as u8]));
        }

        let mut received = 0;
        while sub.receiver.try_recv().is_ok() {
            received += 1;
        }
        assert_eq!(received, SUBSCRIBER_QUEUE_CAPACITY);
    }

    #[tokio::test]
    async fn unsubscribe_removes_subscriber() {
        let room = Room::new();
        let sub = room.subscribe();
        assert_eq!(room.subscriber_count(), 1);
        room.unsubscribe(sub.id);
        assert_eq!(room.subscriber_count(), 0);
    }
}
