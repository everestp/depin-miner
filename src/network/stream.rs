//! gRPC bi-directional stream pipeline.
//!
//! This module manages the entire lifecycle of the miner's connection to the
//! Go gateway:
//!
//!  ```text
//!   ┌──────────────────────────────────────────────────────────────────────┐
//!   │                     StreamManager::run()                             │
//!   │                                                                      │
//!   │   ┌──────────────┐    reconnect loop     ┌──────────────────────┐   │
//!   │   │  Heartbeat   │ ──── Ping ──────────▶ │   Go gRPC Gateway    │   │
//!   │   │  task        │ ◀─── Pong ──────────  │                      │   │
//!   │   └──────────────┘                        │                      │   │
//!   │                                           │  ──── JobBatch ────▶ │   │
//!   │   ┌──────────────┐                        │  ◀─── ProbeResult ── │   │
//!   │   │  Result      │                        └──────────────────────┘   │
//!   │   │  forwarder   │                                                    │
//!   │   └──────────────┘                                                    │
//!   └──────────────────────────────────────────────────────────────────────┘
//!  ```
//!
//! ## Reconnection strategy
//!
//! On any stream error the manager enters an **exponential backoff with full
//! jitter** loop before attempting to reconnect:
//!
//! ```text
//!   delay = min(cap, rand(0, base * 2^attempt))
//! ```
//!
//! `base` = `config.network.initial_backoff_ms`
//! `cap`  = `config.network.max_backoff_ms`
//!
//! This is the "Full Jitter" strategy from the AWS Architecture Blog which
//! avoids thundering-herd effects when many nodes reconnect simultaneously
//! after a gateway restart.

use std::time::Duration;

use chrono::Utc;
use tokio::sync::mpsc;
use tokio_stream::wrappers::ReceiverStream;
use tonic::transport::{Channel, ClientTlsConfig, Endpoint};
use tonic::Streaming;
use tracing::{debug, error, info, warn};

use crate::{
    config::MinerConfig,
    engine::scheduler::{BatchSubmitter, IncomingBatch, IncomingJob},
    error::MinerError,
    types::metrics::ProbeMetrics,
};

// Import generated protobuf types.
use crate::generated::monitor::{
    monitor_service_client::MonitorServiceClient,
    miner_message, server_message,
    MinerMessage, MinerRegister, Ping, ProbeResult,
    ServerMessage,
};

// ─── Constants ────────────────────────────────────────────────────────────────

/// Maximum reconnection attempts before the daemon gives up and exits.
/// Set to `u32::MAX` for production to retry indefinitely.
const MAX_RECONNECT_ATTEMPTS: u32 = u32::MAX;

// ─── Stream manager ───────────────────────────────────────────────────────────

/// Manages the complete gRPC streaming lifecycle including reconnection.
pub struct StreamManager {
    cfg:            MinerConfig,
    batch_tx:       BatchSubmitter,
    result_rx:      mpsc::Receiver<ProbeMetrics>,
}

impl StreamManager {
    pub fn new(
        cfg:       MinerConfig,
        batch_tx:  BatchSubmitter,
        result_rx: mpsc::Receiver<ProbeMetrics>,
    ) -> Self {
        Self { cfg, batch_tx, result_rx }
    }

    /// Enter the reconnection loop.  This future only resolves if the node
    /// reaches `MAX_RECONNECT_ATTEMPTS` consecutive failures.
    pub async fn run(mut self) -> Result<(), MinerError> {
        let mut attempt: u32 = 0;

        loop {
            match self.connect_and_stream().await {
                Ok(()) => {
                    // Gateway cleanly closed the stream.  Reconnect immediately
                    // (attempt counter reset) – this is normal on rolling deploys.
                    info!("Stream closed cleanly by gateway; reconnecting immediately");
                    attempt = 0;
                }
                Err(e) => {
                    attempt += 1;
                    if attempt >= MAX_RECONNECT_ATTEMPTS {
                        error!(
                            attempt = attempt,
                            error   = %e,
                            "Reached maximum reconnection attempts; giving up"
                        );
                        return Err(e);
                    }
                    let delay = backoff_delay(
                        attempt,
                        self.cfg.network.initial_backoff_ms,
                        self.cfg.network.max_backoff_ms,
                    );
                    warn!(
                        attempt = attempt,
                        delay_ms = delay.as_millis(),
                        error    = %e,
                        "Stream error; backing off before reconnect"
                    );
                    tokio::time::sleep(delay).await;
                }
            }
        }
    }

    // ── Single connection attempt ─────────────────────────────────────────────

    async fn connect_and_stream(&mut self) -> Result<(), MinerError> {
        info!(
            gateway = %self.cfg.network.gateway_addr,
            "Connecting to gateway"
        );

        let channel = build_channel(&self.cfg).await?;
        let mut client = MonitorServiceClient::new(channel)
            .max_decoding_message_size(4 * 1024 * 1024) // 4 MiB
            .max_encoding_message_size(4 * 1024 * 1024);

        // ── Build the outbound message channel ────────────────────────────
        // The gRPC client expects the request body as a Stream.
        // We feed it from a local MPSC sender so heartbeat and result-forwarder
        // tasks can both write to it independently.
        let (outbound_tx, outbound_rx) =
            mpsc::channel::<MinerMessage>(128);

        // ── Send registration message ──────────────────────────────────────
        let register_msg = MinerMessage {
            payload: Some(miner_message::Payload::Register(MinerRegister {
                node_id:      self.cfg.node_id().to_string(),
                version:      env!("CARGO_PKG_VERSION").to_string(),
                region:       self.cfg.region.clone(),
                timestamp_ms: Utc::now().timestamp_millis() as u64,
            })),
        };
        outbound_tx.send(register_msg).await.map_err(|_| {
            MinerError::StreamDead("outbound channel closed before register".to_string())
        })?;

        info!(node_id = %self.cfg.node_id(), "Sent MinerRegister to gateway");

        // ── Open bidirectional stream ──────────────────────────────────────
        let response = client
            .job_stream(ReceiverStream::new(outbound_rx))
            .await
            .map_err(|e| MinerError::StreamDead(e.to_string()))?;

        let mut inbound: Streaming<ServerMessage> = response.into_inner();

        // ── Spawn heartbeat task ───────────────────────────────────────────
        let hb_tx = outbound_tx.clone();
        let hb_interval =
            Duration::from_secs(self.cfg.network.heartbeat_interval_secs);
        let hb_node_id = self.cfg.node_id().to_string();
        let heartbeat_handle = tokio::spawn(heartbeat_loop(hb_tx, hb_interval, hb_node_id));

        // ── Spawn result-forwarder task ────────────────────────────────────
        // We need to move result_rx into the forwarder, but we want to get it
        // back if the stream dies. We use a oneshot to signal the forwarder to
        // stop and reclaim the channel.
        // For simplicity in this implementation we use a select! below instead.

        info!("Stream established; entering receive loop");

        // ── Main inbound receive loop ──────────────────────────────────────
        let result = self
            .receive_loop(&mut inbound, &outbound_tx)
            .await;

        // Signal heartbeat task to stop.
        heartbeat_handle.abort();
        let _ = heartbeat_handle.await;

        result
    }

    /// Read `ServerMessage`s from the inbound stream, dispatch jobs, and
    /// concurrently flush pending probe results back to the gateway.
    async fn receive_loop(
        &mut self,
        inbound:    &mut Streaming<ServerMessage>,
        outbound_tx: &mpsc::Sender<MinerMessage>,
    ) -> Result<(), MinerError> {
        loop {
            tokio::select! {
                // ── Inbound: gateway → miner ───────────────────────────────
                maybe_msg = inbound.message() => {
                    match maybe_msg {
                        Ok(Some(msg)) => {
                            self.handle_server_message(msg).await?;
                        }
                        Ok(None) => {
                            // Stream closed cleanly by the server.
                            info!("Gateway closed the stream (EOF)");
                            return Ok(());
                        }
                        Err(status) => {
                            return Err(MinerError::StreamDead(format!(
                                "gRPC status {}: {}",
                                status.code(),
                                status.message()
                            )));
                        }
                    }
                }

                // ── Outbound: miner result → gateway ──────────────────────
                Some(metrics) = self.result_rx.recv() => {
                    let proto: ProbeResult = metrics.into_proto();
                    let msg = MinerMessage {
                        payload: Some(miner_message::Payload::Result(proto)),
                    };
                    if let Err(e) = outbound_tx.send(msg).await {
                        // Outbound channel closed – stream is gone.
                        return Err(MinerError::StreamDead(format!(
                            "outbound channel closed while sending result: {e}"
                        )));
                    }
                }
            }
        }
    }

    /// Dispatch a `ServerMessage` to the appropriate handler.
    async fn handle_server_message(&self, msg: ServerMessage) -> Result<(), MinerError> {
        match msg.payload {
            Some(server_message::Payload::Pong(pong)) => {
                debug!(
                    server_time_ms = pong.server_time_ms,
                    "Received Pong from gateway"
                );
            }

            Some(server_message::Payload::JobBatch(batch)) => {
                info!(
                    batch_id  = %batch.batch_id,
                    job_count = batch.jobs.len(),
                    "Received JobBatch from gateway"
                );

                let incoming = IncomingBatch {
                    batch_id: batch.batch_id,
                    jobs:     batch
                        .jobs
                        .into_iter()
                        .map(|j| IncomingJob {
                            job_id:     j.job_id,
                            target_url: j.target_url,
                            timeout_ms: j.timeout_ms,
                        })
                        .collect(),
                };

                self.batch_tx.submit(incoming).await?;
            }

            None => {
                warn!("Received ServerMessage with empty payload; ignoring");
            }
        }

        Ok(())
    }
}

// ─── Heartbeat loop ───────────────────────────────────────────────────────────

/// Fires a `Ping` message on `tx` every `interval`.
///
/// If the outbound channel is closed the loop exits quietly – the main stream
/// task will notice the error and trigger reconnection.
async fn heartbeat_loop(
    tx:       mpsc::Sender<MinerMessage>,
    interval: Duration,
    node_id:  String,
) {
    let mut ticker = tokio::time::interval(interval);
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

    loop {
        ticker.tick().await;

        let ping = MinerMessage {
            payload: Some(miner_message::Payload::Ping(Ping {
                timestamp_ms: Utc::now().timestamp_millis() as u64,
                node_id:      node_id.clone(),
            })),
        };

        match tx.send(ping).await {
            Ok(()) => {
                debug!("Heartbeat ping sent");
            }
            Err(_) => {
                debug!("Heartbeat: outbound channel closed; stopping");
                return;
            }
        }
    }
}

// ─── Channel builder ──────────────────────────────────────────────────────────

/// Construct the underlying `tonic` transport channel to the gateway.
async fn build_channel(cfg: &MinerConfig) -> Result<Channel, MinerError> {
    let connect_timeout =
        Duration::from_millis(cfg.network.gateway_connect_timeout_ms);

    let mut endpoint = Endpoint::from_shared(cfg.network.gateway_addr.clone())
        .map_err(|e| MinerError::GatewayConnectTimeout {
            timeout_ms: cfg.network.gateway_connect_timeout_ms,
            reason:     e.to_string(),
        })?
        .connect_timeout(connect_timeout)
        .tcp_keepalive(Some(Duration::from_secs(60)))
        .http2_keep_alive_interval(Duration::from_secs(30))
        .keep_alive_timeout(Duration::from_secs(10))
        .keep_alive_while_idle(true);

    if cfg.network.tls_enabled {
        let tls = ClientTlsConfig::new().with_native_roots();
        endpoint = endpoint.tls_config(tls).map_err(|e| {
            MinerError::GatewayTlsError(e.to_string())
        })?;
    }

    endpoint
        .connect()
        .await
        .map_err(|e| MinerError::GatewayConnectTimeout {
            timeout_ms: cfg.network.gateway_connect_timeout_ms,
            reason:     e.to_string(),
        })
}

// ─── Backoff ──────────────────────────────────────────────────────────────────

/// Full-jitter exponential backoff.
///
/// ```text
/// delay = rand(0, min(cap, base * 2^attempt))
/// ```
fn backoff_delay(attempt: u32, base_ms: u64, cap_ms: u64) -> Duration {
    // Prevent overflow: cap the exponent.
    let exp = attempt.min(30) as u64;
    let ceiling = cap_ms.min(base_ms.saturating_mul(1u64.saturating_shl(exp as u32)));
    // Apply full jitter: pick a random value in [0, ceiling].
    let jittered = fastrand::u64(0..=ceiling.max(1));
    Duration::from_millis(jittered)
}
