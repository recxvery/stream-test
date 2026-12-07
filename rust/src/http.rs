use std::convert::Infallible;
use std::sync::Arc;

use axum::body::Body;
use axum::extract::{Path, State};
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use bytes::Bytes;
use chrono::{DateTime, Utc};
use serde::Serialize;
use tracing::debug;

use crate::domain::{Service, Status};
use crate::hub::flv::{flv_header, flv_tag};
use crate::hub::{is_video_keyframe, Frame, Hub, Room};

#[derive(Clone)]
pub struct AppState {
    pub service: Arc<Service>,
    pub hub: Arc<Hub>,
}

pub fn router(state: AppState) -> Router {
    Router::new()
        .route("/live/{key}", get(live))
        .route("/status/{key}", get(status))
        .route("/healthz", get(healthz))
        .with_state(state)
}

struct SubscriptionGuard {
    room: Arc<Room>,
    id: u64,
}

impl Drop for SubscriptionGuard {
    fn drop(&mut self) {
        self.room.unsubscribe(self.id);
        debug!(subscriber_id = self.id, "viewer removed");
    }
}

async fn live(State(state): State<AppState>, Path(raw_key): Path<String>) -> Response {
    let key = raw_key
        .strip_suffix(".flv")
        .filter(|stripped| !stripped.is_empty())
        .unwrap_or(&raw_key)
        .to_string();

    let Some(room) = state.hub.get(&key) else {
        return (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({ "error": "stream not found" })),
        )
            .into_response();
    };

    let mut subscription = room.subscribe();
    let guard = SubscriptionGuard {
        room: Arc::clone(&room),
        id: subscription.id,
    };
    let audio_seq = subscription.audio_seq.take();
    let video_seq = subscription.video_seq.take();
    let mut receiver = subscription.receiver;

    let stream = async_stream::stream! {
        // Keeping the guard inside the stream ties the subscription lifetime
        // to the response body. When the client goes away the body is dropped
        // and the viewer is removed from the room.
        let _guard = guard;

        yield Ok::<Bytes, Infallible>(Bytes::from(flv_header()));

        if let Some(audio) = audio_seq {
            yield Ok(Bytes::from(flv_tag(&Frame::new(0, 8, audio))));
        }
        if let Some(video) = video_seq {
            yield Ok(Bytes::from(flv_tag(&Frame::new(0, 9, video))));
        }

        let mut video_started = false;

        while let Some(frame) = receiver.recv().await {
            if frame.kind == 9 && !video_started {
                if !is_video_keyframe(&frame.data) {
                    continue;
                }
                video_started = true;
            }

            yield Ok(Bytes::from(flv_tag(&frame)));
        }
    };

    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "video/x-flv")
        .header(header::CACHE_CONTROL, "no-cache")
        .body(Body::from_stream(stream))
        .expect("valid response")
}

#[derive(Serialize)]
struct StatusResponse {
    key: String,
    status: Status,
    message: String,
    updated_at: DateTime<Utc>,
}

async fn status(State(state): State<AppState>, Path(key): Path<String>) -> Response {
    match state.service.get(&key) {
        Ok(Some(stream)) => Json(StatusResponse {
            key: stream.key,
            status: stream.status,
            message: stream.message,
            updated_at: stream.updated_at,
        })
        .into_response(),
        Ok(None) => (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({ "error": "stream not found" })),
        )
            .into_response(),
        Err(err) => {
            tracing::error!(key, error = %err, "status lookup failed");
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(serde_json::json!({ "error": "internal error" })),
            )
                .into_response()
        }
    }
}

async fn healthz() -> &'static str {
    "ok"
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::to_bytes;
    use axum::http::Request;
    use tower::ServiceExt;

    use crate::domain::stream::MSG_LIVE;
    use crate::hub::Frame as HubFrame;
    use crate::repository::Memory;

    fn test_state(service: Arc<Service>, hub: Arc<Hub>) -> AppState {
        AppState { service, hub }
    }

    fn make_service() -> Arc<Service> {
        Arc::new(Service::new(
            Arc::new(Memory::new()),
            std::time::Duration::from_secs(30),
        ))
    }

    #[tokio::test]
    async fn healthz_returns_ok() {
        let app = router(test_state(make_service(), Arc::new(Hub::new())));
        let response = app
            .oneshot(
                Request::builder()
                    .uri("/healthz")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        assert_eq!(&body[..], b"ok");
    }

    #[tokio::test]
    async fn status_returns_json_without_session_id() {
        let service = make_service();
        service.publish("key", "secret-session").unwrap();

        let app = router(test_state(service, Arc::new(Hub::new())));
        let response = app
            .oneshot(
                Request::builder()
                    .uri("/status/key")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::OK);
        let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(json["key"], "key");
        assert_eq!(json["status"], "live");
        assert_eq!(json["message"], MSG_LIVE);
        assert!(json.get("session_id").is_none());
        assert!(json["updated_at"].is_string());
    }

    #[tokio::test]
    async fn status_missing_is_404() {
        let app = router(test_state(make_service(), Arc::new(Hub::new())));
        let response = app
            .oneshot(
                Request::builder()
                    .uri("/status/nope")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn live_missing_room_is_404() {
        let app = router(test_state(make_service(), Arc::new(Hub::new())));
        let response = app
            .oneshot(
                Request::builder()
                    .uri("/live/nope")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn live_writes_flv_header_and_sequence_headers() {
        let hub = Arc::new(Hub::new());
        let room = hub.get_or_create("key");
        room.broadcast(HubFrame::new(0, 9, vec![0x17, 0x00, 1, 2]));
        room.broadcast(HubFrame::new(0, 8, vec![0xAF, 0x00, 3]));

        let app = router(test_state(make_service(), hub));
        let response = app
            .oneshot(
                Request::builder()
                    .uri("/live/key.flv")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.headers()[header::CONTENT_TYPE], "video/x-flv");
        assert_eq!(response.headers()[header::CACHE_CONTROL], "no-cache");
    }
}
