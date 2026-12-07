use std::collections::VecDeque;
use std::io;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{bail, Context, Result};
use rml_rtmp::handshake::{Handshake, HandshakeProcessResult, PeerType};
use rml_rtmp::sessions::{
    ServerSession, ServerSessionConfig, ServerSessionEvent, ServerSessionResult,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::watch;
use tracing::{debug, info, warn};

use crate::domain::Service;
use crate::hub::Hub;

use super::session::Session;

const MAX_CONNECTIONS: u32 = 1000;
const READ_BUFFER_SIZE: usize = 16 * 1024;

pub async fn run(
    service: Arc<Service>,
    hub: Arc<Hub>,
    addr: String,
    read_timeout: Duration,
    mut shutdown: watch::Receiver<bool>,
) -> Result<()> {
    let listener = TcpListener::bind(&addr)
        .await
        .with_context(|| format!("rtmp listen {addr}"))?;

    let active = Arc::new(AtomicU32::new(0));
    let session_counter = Arc::new(AtomicU64::new(0));

    loop {
        tokio::select! {
            _ = shutdown_requested(&mut shutdown) => break,
            accepted = listener.accept() => {
                let (stream, remote) = match accepted {
                    Ok(value) => value,
                    Err(err) => {
                        warn!(error = %err, "rtmp accept failed");
                        continue;
                    }
                };

                let current = active.fetch_add(1, Ordering::SeqCst) + 1;
                if current > MAX_CONNECTIONS {
                    active.fetch_sub(1, Ordering::SeqCst);
                    warn!(%remote, "too many rtmp connections, rejecting");
                    drop(stream);
                    continue;
                }

                let id = format!(
                    "sess-{}",
                    session_counter.fetch_add(1, Ordering::SeqCst) + 1
                );
                let service = Arc::clone(&service);
                let hub = Arc::clone(&hub);
                let active = Arc::clone(&active);

                info!(session_id = %id, %remote, "new_connection");

                tokio::spawn(async move {
                    let result =
                        handle_connection(stream, service, hub, id.clone(), read_timeout).await;
                    if let Err(err) = result {
                        debug!(session_id = %id, error = %err, "rtmp connection ended");
                    }
                    active.fetch_sub(1, Ordering::SeqCst);
                });
            }
        }
    }

    info!("rtmp server stopped");
    Ok(())
}

async fn handle_connection(
    mut stream: TcpStream,
    service: Arc<Service>,
    hub: Arc<Hub>,
    session_id: String,
    read_timeout: Duration,
) -> Result<()> {
    let mut buffer = [0u8; READ_BUFFER_SIZE];
    let mut handshake = Handshake::new(PeerType::Server);

    let remaining_bytes = loop {
        let read = read_with_timeout(&mut stream, &mut buffer, read_timeout).await?;
        if read == 0 {
            bail!("eof during handshake");
        }

        match handshake.process_bytes(&buffer[..read])? {
            HandshakeProcessResult::InProgress { response_bytes } => {
                stream.write_all(&response_bytes).await?;
            }
            HandshakeProcessResult::Completed {
                response_bytes,
                remaining_bytes,
            } => {
                stream.write_all(&response_bytes).await?;
                break remaining_bytes;
            }
        }
    };

    let config = ServerSessionConfig::new();
    let (mut rtmp_session, initial_results) = ServerSession::new(config)?;
    let mut handler = Session::new(service, hub, session_id);

    process_results(
        initial_results,
        &mut rtmp_session,
        &mut handler,
        &mut stream,
    )
    .await?;

    if !remaining_bytes.is_empty() {
        let results = rtmp_session.handle_input(&remaining_bytes)?;
        process_results(results, &mut rtmp_session, &mut handler, &mut stream).await?;
    }

    loop {
        let read = match read_with_timeout(&mut stream, &mut buffer, read_timeout).await {
            Ok(read) => read,
            Err(err) => {
                info!(
                    key = ?handler.stream_key(),
                    session_id = handler.session_id(),
                    reason = %err,
                    "rtmp read ended"
                );
                break;
            }
        };

        if read == 0 {
            info!(
                key = ?handler.stream_key(),
                session_id = handler.session_id(),
                reason = "eof",
                "rtmp read ended"
            );
            break;
        }

        let results = rtmp_session.handle_input(&buffer[..read])?;
        process_results(results, &mut rtmp_session, &mut handler, &mut stream).await?;
    }

    // Drop fires `Session::on_disconnect`, which starts the grace timer if the
    // stream was live and not gracefully finished.
    Ok(())
}

async fn read_with_timeout(
    stream: &mut TcpStream,
    buffer: &mut [u8],
    read_timeout: Duration,
) -> io::Result<usize> {
    match tokio::time::timeout(read_timeout, stream.read(buffer)).await {
        Ok(result) => result,
        Err(_) => Err(io::Error::new(io::ErrorKind::TimedOut, "rtmp read timeout")),
    }
}

async fn process_results(
    results: Vec<ServerSessionResult>,
    rtmp_session: &mut ServerSession,
    handler: &mut Session,
    stream: &mut TcpStream,
) -> Result<()> {
    let mut queue: VecDeque<ServerSessionResult> = results.into();

    while let Some(result) = queue.pop_front() {
        match result {
            ServerSessionResult::OutboundResponse(packet) => {
                stream.write_all(&packet.bytes).await?;
            }
            ServerSessionResult::RaisedEvent(event) => {
                let extra = handle_event(event, rtmp_session, handler)?;
                for item in extra.into_iter().rev() {
                    queue.push_front(item);
                }
            }
            ServerSessionResult::UnhandleableMessageReceived(_) => {
                debug!("unhandled rtmp message");
            }
        }
    }

    Ok(())
}

fn handle_event(
    event: ServerSessionEvent,
    rtmp_session: &mut ServerSession,
    handler: &mut Session,
) -> Result<Vec<ServerSessionResult>> {
    match event {
        ServerSessionEvent::ConnectionRequested {
            request_id,
            app_name,
        } => {
            debug!(app_name, "rtmp connect accepted");
            Ok(rtmp_session.accept_request(request_id)?)
        }
        ServerSessionEvent::ReleaseStreamRequested { request_id, .. } => {
            Ok(rtmp_session.accept_request(request_id)?)
        }
        ServerSessionEvent::PublishStreamRequested {
            request_id,
            app_name,
            stream_key,
            ..
        } => {
            debug!(app_name, stream_key, "publish requested");
            match handler.on_publish(&stream_key) {
                Ok(()) => Ok(rtmp_session.accept_request(request_id)?),
                Err(err) => {
                    warn!(stream_key, error = %err, "publish rejected");
                    Ok(rtmp_session.reject_request(
                        request_id,
                        "NetStream.Publish.BadName",
                        &err.to_string(),
                    )?)
                }
            }
        }
        ServerSessionEvent::PublishStreamFinished { stream_key, .. } => {
            handler.on_finish(&stream_key);
            Ok(Vec::new())
        }
        ServerSessionEvent::AudioDataReceived {
            stream_key,
            data,
            timestamp,
            ..
        } => {
            if handler.stream_key() == Some(stream_key.as_str()) {
                handler.on_audio(timestamp.value, data);
            }
            Ok(Vec::new())
        }
        ServerSessionEvent::VideoDataReceived {
            stream_key,
            data,
            timestamp,
            ..
        } => {
            if handler.stream_key() == Some(stream_key.as_str()) {
                handler.on_video(timestamp.value, data);
            }
            Ok(Vec::new())
        }
        ServerSessionEvent::UnhandleableAmf0Command { command_name, .. } => {
            // rml_rtmp handles deleteStream and closeStream itself; FCUnpublish
            // is not part of its state machine, so treat it as a graceful stop.
            if command_name == "FCUnpublish" || command_name == "deleteStream" {
                handler.on_finish_current();
            } else {
                debug!(command_name, "unhandled amf0 command");
            }
            Ok(Vec::new())
        }
        other => {
            debug!(event = ?other, "rtmp event ignored");
            Ok(Vec::new())
        }
    }
}

async fn shutdown_requested(rx: &mut watch::Receiver<bool>) {
    if *rx.borrow() {
        return;
    }
    let _ = rx.changed().await;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn timeout_uses_io_timed_out_kind() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let client = tokio::spawn(async move { TcpStream::connect(addr).await.unwrap() });
        let (mut server, _) = listener.accept().await.unwrap();
        let _client = client.await.unwrap();

        let mut buffer = [0u8; 8];
        let err = read_with_timeout(&mut server, &mut buffer, Duration::from_millis(10))
            .await
            .unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::TimedOut);
    }

    #[tokio::test]
    async fn shutdown_watch_wakes_sleeper() {
        let (tx, mut rx) = watch::channel(false);
        let waiter = tokio::spawn(async move { shutdown_requested(&mut rx).await });
        tokio::task::yield_now().await;
        tx.send(true).unwrap();
        waiter.await.unwrap();
    }
}
