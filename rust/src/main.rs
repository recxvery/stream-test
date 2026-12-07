mod config;
mod domain;
mod http;
mod hub;
mod repository;
mod rtmp;

use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::watch;
use tokio::time::timeout;
use tracing::{error, info};
use tracing_subscriber::EnvFilter;

use crate::config::Config;
use crate::domain::Service;
use crate::http::AppState;
use crate::hub::Hub;
use crate::repository::Memory;

const SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(10);

#[tokio::main]
async fn main() -> ExitCode {
    tracing_subscriber::fmt()
        .json()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .init();

    let config = match Config::load() {
        Ok(config) => config,
        Err(err) => {
            error!(error = %err, "config load failed");
            return ExitCode::FAILURE;
        }
    };

    let service = Arc::new(Service::new(Arc::new(Memory::new()), config.grace_timeout));
    let hub = Arc::new(Hub::new());

    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    {
        let shutdown_tx = shutdown_tx.clone();
        tokio::spawn(async move {
            shutdown_signal().await;
            info!("signal received, shutting down");
            let _ = shutdown_tx.send(true);
        });
    }

    let http_listener =
        match tokio::net::TcpListener::bind(config::bind_addr(&config.http_addr)).await {
            Ok(listener) => listener,
            Err(err) => {
                error!(addr = %config.http_addr, error = %err, "http listen failed");
                return ExitCode::FAILURE;
            }
        };

    info!(addr = %config.rtmp_addr, "rtmp starting");
    info!(addr = %config.http_addr, "http starting");

    let mut rtmp_handle = tokio::spawn(rtmp::run(
        Arc::clone(&service),
        Arc::clone(&hub),
        config::bind_addr(&config.rtmp_addr),
        config.read_timeout,
        shutdown_rx.clone(),
    ));

    let app = http::router(AppState { service, hub });
    let mut http_shutdown = shutdown_rx.clone();
    let mut http_handle = tokio::spawn(async move {
        axum::serve(http_listener, app)
            .with_graceful_shutdown(async move { wait_for_shutdown(&mut http_shutdown).await })
            .await
    });

    let mut main_shutdown = shutdown_rx.clone();
    tokio::select! {
        result = &mut rtmp_handle => {
            report_rtmp(result);
            let _ = shutdown_tx.send(true);
            match timeout(SHUTDOWN_TIMEOUT, &mut http_handle).await {
                Ok(result) => report_http(result),
                Err(_) => error!("http shutdown timeout"),
            }
        }
        result = &mut http_handle => {
            report_http(result);
            let _ = shutdown_tx.send(true);
            match timeout(SHUTDOWN_TIMEOUT, &mut rtmp_handle).await {
                Ok(result) => report_rtmp(result),
                Err(_) => error!("rtmp shutdown timeout"),
            }
        }
        _ = wait_for_shutdown(&mut main_shutdown) => {
            match timeout(SHUTDOWN_TIMEOUT, &mut rtmp_handle).await {
                Ok(result) => report_rtmp(result),
                Err(_) => error!("rtmp shutdown timeout"),
            }
            match timeout(SHUTDOWN_TIMEOUT, &mut http_handle).await {
                Ok(result) => report_http(result),
                Err(_) => error!("http shutdown timeout"),
            }
        }
    }

    info!("stopped");
    ExitCode::SUCCESS
}

fn report_rtmp(result: Result<anyhow::Result<()>, tokio::task::JoinError>) {
    match result {
        Ok(Ok(())) => info!("rtmp stopped"),
        Ok(Err(err)) => error!(error = %err, "rtmp server error"),
        Err(err) => error!(error = %err, "rtmp task error"),
    }
}

fn report_http(result: Result<std::io::Result<()>, tokio::task::JoinError>) {
    match result {
        Ok(Ok(())) => info!("http stopped"),
        Ok(Err(err)) => error!(error = %err, "http server error"),
        Err(err) => error!(error = %err, "http task error"),
    }
}

async fn wait_for_shutdown(rx: &mut watch::Receiver<bool>) {
    loop {
        if *rx.borrow() {
            return;
        }
        if rx.changed().await.is_err() {
            return;
        }
    }
}

async fn shutdown_signal() {
    let ctrl_c = async {
        if let Err(err) = tokio::signal::ctrl_c().await {
            error!(error = %err, "failed to install ctrl-c handler");
        }
    };

    #[cfg(unix)]
    let terminate = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut signal) => {
                signal.recv().await;
            }
            Err(err) => error!(error = %err, "failed to install SIGTERM handler"),
        }
    };

    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => {}
        _ = terminate => {}
    }
}
