//! Latency-phasing execution engine.
//!
//! Each call to [`probe_target`] drives a single uptime probe through four
//! explicitly timed network phases:
//!
//! ```text
//!  ┌─────────────────────────────────────────────────────────────────────┐
//!  │  Phase 1 – DNS    │  Phase 2 – TCP   │  Phase 3 – TLS  │  Phase 4  │
//!  │  Resolver lookup  │  SYN handshake   │  TLS Finished   │   TTFB    │
//!  └─────────────────────────────────────────────────────────────────────┘
//!       ↑ Instant                                               ↑ Instant
//! ```
//!
//! Timing is captured with [`std::time::Instant`] which on Linux resolves to
//! `clock_gettime(CLOCK_MONOTONIC)` — nanosecond resolution, immune to wall-
//! clock adjustments.
//!
//! The entire probe is wrapped in [`tokio::time::timeout`] so that a stalled
//! server can never hold a worker thread indefinitely.

use std::{
    net::SocketAddr,
    sync::Arc,
    time::{Duration, Instant},
};

use anyhow::Context;
use hickory_resolver::TokioAsyncResolver;
use http_body_util::{BodyExt, Empty};
use hyper::{Request, body::Bytes};
use hyper_util::rt::TokioIo;
use rustls::pki_types::ServerName;
use tokio::net::TcpStream;
use tokio::time::timeout;
use tokio_rustls::TlsConnector;
use tracing::{debug, instrument, warn};
use url::Url;

use crate::{
    config::WorkerConfig,
    error::MinerError,
    types::metrics::{LatencyPhases, ProbeMetrics},
};

// ─── Shared worker state ──────────────────────────────────────────────────────

/// Resources shared across all probe workers within a single scheduler.
///
/// `Clone` is O(1) – all fields are `Arc`-backed.
#[derive(Clone)]
pub struct WorkerContext {
    /// Async DNS resolver – shared so the resolver's internal cache is reused.
    pub resolver: Arc<TokioAsyncResolver>,

    /// Pre-built TLS connector using the system's native root store.
    pub tls_connector: TlsConnector,

    /// Worker configuration (timeouts, pool sizes).
    pub cfg: WorkerConfig,

    /// This node's identifier, embedded in every `ProbeMetrics` response.
    pub node_id: Arc<String>,
}

impl WorkerContext {
    /// Construct a new [`WorkerContext`].
    ///
    /// Builds a TLS connector from the compiled-in WebPKI root store so that
    /// the binary has no runtime dependency on the system certificate bundle.
    pub fn new(cfg: WorkerConfig, node_id: String) -> anyhow::Result<Self> {
        // ── DNS Resolver ───────────────────────────────────────────────────
        // Use the system's configured resolvers (`/etc/resolv.conf` on Linux).
        let resolver = TokioAsyncResolver::tokio_from_system_conf()
            .context("failed to initialise DNS resolver from system config")?;

        // ── TLS Connector ──────────────────────────────────────────────────
        // Populate the root certificate store from the compiled-in WebPKI
        // bundle.  This avoids a dependency on the host OS certificate store.
        let mut root_store = rustls::RootCertStore::empty();
        root_store.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());

        let tls_config = rustls::ClientConfig::builder()
            .with_root_certificates(root_store)
            .with_no_client_auth();

        let tls_connector = TlsConnector::from(Arc::new(tls_config));

        Ok(Self {
            resolver: Arc::new(resolver),
            tls_connector,
            cfg,
            node_id: Arc::new(node_id),
        })
    }
}

// ─── Job descriptor ───────────────────────────────────────────────────────────

/// Lightweight descriptor passed from the scheduler to a worker task.
#[derive(Debug, Clone)]
pub struct JobDescriptor {
    pub job_id:     String,
    pub batch_id:   String,
    pub target_url: String,
    /// Per-job timeout override from the gateway (falls back to config default).
    pub timeout_ms: u32,
}

// ─── Public entry point ───────────────────────────────────────────────────────

/// Execute a single uptime probe and return a fully-populated [`ProbeMetrics`].
///
/// The outer [`tokio::time::timeout`] is the hard wall-clock ceiling.  Any
/// phase that stalls causes the whole probe to be aborted and returns a
/// `TtfbTimeout` (or appropriate phase error) wrapped in a *failure* result.
///
/// # Design note – why not `reqwest`?
///
/// `reqwest` abstracts away the individual connection phases.  To achieve true
/// phase isolation we drop one level lower and use:
///   - `hickory-resolver` for DNS (with its own cache)
///   - `tokio::net::TcpStream` for TCP
///   - `tokio-rustls` for TLS
///   - `hyper` HTTP/1.1 for the request-response exchange
///
/// This gives nanosecond-precision `Instant` timestamps around each phase
/// boundary.
#[instrument(skip(ctx), fields(job_id = %job.job_id, url = %job.target_url))]
pub async fn probe_target(job: JobDescriptor, ctx: WorkerContext) -> ProbeMetrics {
    let timeout_duration = Duration::from_millis(
        if job.timeout_ms > 0 {
            job.timeout_ms as u64
        } else {
            ctx.cfg.default_probe_timeout_ms
        },
    );

    // Wrap the entire probe in a hard timeout so a stalled server can never
    // monopolise a worker semaphore slot indefinitely.
    match timeout(timeout_duration, run_probe(&job, &ctx)).await {
        Ok(result) => result,
        Err(_elapsed) => {
            warn!(
                job_id = %job.job_id,
                url    = %job.target_url,
                timeout_ms = timeout_duration.as_millis(),
                "Probe timed out"
            );
            ProbeMetrics::failure(
                job.job_id,
                job.batch_id,
                ctx.node_id.as_str(),
                job.target_url.clone(),
                LatencyPhases::default(), // no partial timing available at this level
                &MinerError::TtfbTimeout {
                    url:        job.target_url,
                    timeout_ms: timeout_duration.as_millis() as u64,
                },
            )
        }
    }
}

// ─── Internal probe runner ────────────────────────────────────────────────────

/// Drives the four-phase probe and returns structured metrics.
async fn run_probe(job: &JobDescriptor, ctx: &WorkerContext) -> ProbeMetrics {
    let total_start = Instant::now();

    match execute_phases(job, ctx, total_start).await {
        Ok((metrics, status_code)) => {
            debug!(
                job_id      = %job.job_id,
                status      = status_code,
                total_us    = metrics.total.as_micros(),
                "Probe succeeded"
            );
            ProbeMetrics::success(
                job.job_id.clone(),
                job.batch_id.clone(),
                ctx.node_id.as_str(),
                job.target_url.clone(),
                status_code,
                metrics,
            )
        }
        Err(err) => {
            warn!(
                job_id  = %job.job_id,
                url     = %job.target_url,
                kind    = err.kind_tag(),
                error   = %err,
                "Probe failed"
            );
            ProbeMetrics::failure(
                job.job_id.clone(),
                job.batch_id.clone(),
                ctx.node_id.as_str(),
                job.target_url.clone(),
                LatencyPhases {
                    total: total_start.elapsed(),
                    ..Default::default()
                },
                &err,
            )
        }
    }
}

/// Execute all four network phases, returning latency breakdown + HTTP status.
async fn execute_phases(
    job:         &JobDescriptor,
    ctx:         &WorkerContext,
    total_start: Instant,
) -> Result<(LatencyPhases, u16), MinerError> {
    // ── Parse URL ──────────────────────────────────────────────────────────
    let url = Url::parse(&job.target_url)
        .map_err(|_| MinerError::InvalidHost(job.target_url.clone()))?;

    let scheme = url.scheme();
    if scheme != "http" && scheme != "https" {
        return Err(MinerError::InvalidHost(job.target_url.clone()));
    }

    let is_https = scheme == "https";
    let host = url
        .host_str()
        .ok_or_else(|| MinerError::InvalidHost(url.to_string()))?
        .to_owned();
    let port = url
        .port_or_known_default()
        .ok_or_else(|| MinerError::InvalidHost(url.to_string()))?;
    let path_and_query = url[url::Position::BeforePath..].to_owned();
    let path_and_query = if path_and_query.is_empty() {
        "/".to_owned()
    } else {
        path_and_query
    };

    // ─────────────────────────────────────────────────────────────────────
    // PHASE 1 – DNS Resolution
    // ─────────────────────────────────────────────────────────────────────
    let dns_start = Instant::now();
    let lookup = ctx
        .resolver
        .lookup_ip(host.as_str())
        .await
        .map_err(|e| MinerError::DnsResolutionFailed {
            host:   host.clone(),
            reason: e.to_string(),
        })?;
    let dns_duration = dns_start.elapsed();

    let ip = lookup
        .iter()
        .next()
        .ok_or_else(|| MinerError::DnsResolutionFailed {
            host:   host.clone(),
            reason: "resolver returned zero records".to_string(),
        })?;

    let addr = SocketAddr::new(ip, port);

    debug!(
        job_id   = %job.job_id,
        host     = %host,
        resolved = %ip,
        dns_us   = dns_duration.as_micros(),
        "Phase 1 – DNS resolved"
    );

    // ─────────────────────────────────────────────────────────────────────
    // PHASE 2 – TCP Connection
    // ─────────────────────────────────────────────────────────────────────
    let tcp_start = Instant::now();
    let tcp_stream = TcpStream::connect(addr).await.map_err(|e| {
        use std::io::ErrorKind;
        match e.kind() {
            ErrorKind::ConnectionRefused => MinerError::ConnectionRefused {
                addr: addr.to_string(),
            },
            _ => MinerError::ConnectionTimeout {
                addr:   addr.to_string(),
                reason: e.to_string(),
            },
        }
    })?;
    let tcp_duration = tcp_start.elapsed();

    // Enable TCP_NODELAY to minimise latency on small request packets.
    let _ = tcp_stream.set_nodelay(true);

    debug!(
        job_id  = %job.job_id,
        addr    = %addr,
        tcp_us  = tcp_duration.as_micros(),
        "Phase 2 – TCP connected"
    );

    // ─────────────────────────────────────────────────────────────────────
    // PHASE 3 – TLS Handshake (HTTPS only)
    // ─────────────────────────────────────────────────────────────────────
    let (tls_duration, status, ttfb_duration) = if is_https {
        let server_name = ServerName::try_from(host.clone()).map_err(|e| {
            MinerError::TlsHandshakeFailed {
                host:   host.clone(),
                reason: e.to_string(),
            }
        })?;

        let tls_start = Instant::now();
        let tls_stream = ctx
            .tls_connector
            .connect(server_name, tcp_stream)
            .await
            .map_err(|e| MinerError::TlsHandshakeFailed {
                host:   host.clone(),
                reason: e.to_string(),
            })?;
        let tls_duration = tls_start.elapsed();

        debug!(
            job_id  = %job.job_id,
            tls_us  = tls_duration.as_micros(),
            "Phase 3 – TLS handshake complete"
        );

        // ─────────────────────────────────────────────────────────────────
        // PHASE 4 – TTFB over TLS (HTTP/1.1)
        // ─────────────────────────────────────────────────────────────────
        let (status, ttfb) =
            measure_ttfb_https(TokioIo::new(tls_stream), &host, &path_and_query, &job.job_id)
                .await?;

        (tls_duration, status, ttfb)
    } else {
        // ─────────────────────────────────────────────────────────────────
        // PHASE 4 – TTFB over plain TCP (HTTP/1.1)
        // ─────────────────────────────────────────────────────────────────
        let (status, ttfb) =
            measure_ttfb_http(TokioIo::new(tcp_stream), &host, &path_and_query, &job.job_id)
                .await?;

        (Duration::ZERO, status, ttfb)
    };

    let total_duration = total_start.elapsed();

    let latency = LatencyPhases {
        dns:   dns_duration,
        tcp:   tcp_duration,
        tls:   tls_duration,
        ttfb:  ttfb_duration,
        total: total_duration,
    };

    // ── HTTP status classification ─────────────────────────────────────────
    classify_status(&job.target_url, status)?;

    Ok((latency, status))
}

// ─── Phase 4 helpers ──────────────────────────────────────────────────────────

type IoBox = TokioIo<tokio_rustls::client::TlsStream<TcpStream>>;
type PlainIoBox = TokioIo<TcpStream>;

/// Measure TTFB over an established TLS stream.
async fn measure_ttfb_https(
    io:             IoBox,
    host:           &str,
    path_and_query: &str,
    job_id:         &str,
) -> Result<(u16, Duration), MinerError> {
    let (mut sender, conn) = hyper::client::conn::http1::handshake(io)
        .await
        .map_err(|e| MinerError::Internal(anyhow::anyhow!("HTTP/1.1 handshake: {e}")))?;

    // Drive the connection in a detached task; it will terminate when `sender`
    // is dropped or the response body is consumed.
    tokio::spawn(async move {
        if let Err(e) = conn.await {
            debug!(job_id = %job_id, "HTTP connection closed: {e}");
        }
    });

    send_request_and_measure(&mut sender, host, path_and_query, job_id).await
}

/// Measure TTFB over a plain (non-TLS) TCP stream.
async fn measure_ttfb_http(
    io:             PlainIoBox,
    host:           &str,
    path_and_query: &str,
    job_id:         &str,
) -> Result<(u16, Duration), MinerError> {
    let (mut sender, conn) = hyper::client::conn::http1::handshake(io)
        .await
        .map_err(|e| MinerError::Internal(anyhow::anyhow!("HTTP/1.1 handshake: {e}")))?;

    tokio::spawn(async move {
        if let Err(e) = conn.await {
            debug!(job_id = %job_id, "HTTP connection closed: {e}");
        }
    });

    send_request_and_measure(&mut sender, host, path_and_query, job_id).await
}

/// Build the HTTP GET request, fire it, and time until the first response byte.
async fn send_request_and_measure<B>(
    sender:         &mut hyper::client::conn::http1::SendRequest<B>,
    host:           &str,
    path_and_query: &str,
    job_id:         &str,
) -> Result<(u16, Duration), MinerError>
where
    B: hyper::body::Body + Default + Send + 'static,
    B::Data: Send,
    B::Error: Into<Box<dyn std::error::Error + Send + Sync>>,
{
    let request = Request::builder()
        .method("GET")
        .uri(path_and_query)
        .header("Host", host)
        .header("User-Agent", "depin-miner/0.1.0")
        .header("Accept", "*/*")
        .header("Connection", "close")
        .body(B::default())
        .map_err(|e| MinerError::Internal(anyhow::anyhow!("request build: {e}")))?;

    let ttfb_start = Instant::now();
    let response = sender
        .send_request(request)
        .await
        .map_err(|e| MinerError::Internal(anyhow::anyhow!("send_request: {e}")))?;

    // `send_request` resolves once headers are received – that IS TTFB.
    let ttfb_duration = ttfb_start.elapsed();
    let status = response.status().as_u16();

    debug!(
        job_id  = %job_id,
        status  = status,
        ttfb_us = ttfb_duration.as_micros(),
        "Phase 4 – TTFB measured"
    );

    // Drain and discard the response body so the connection shuts down cleanly.
    // We explicitly ignore body errors since we have already captured TTFB.
    let _ = response.into_body().collect().await;

    Ok((status, ttfb_duration))
}

// ─── Status classification ────────────────────────────────────────────────────

/// Map an HTTP status code to a `MinerError` if the probe should be recorded
/// as failed, or return `Ok(())` if the status is acceptable.
fn classify_status(url: &str, status: u16) -> Result<(), MinerError> {
    match status {
        200..=299 => Ok(()),
        // DDoS / bot-protection gates
        403 | 429 => Err(MinerError::TargetDdosProtectionTriggered {
            url:    url.to_string(),
            status,
        }),
        400..=499 => Err(MinerError::HttpClientError {
            url:    url.to_string(),
            status,
        }),
        500..=599 => Err(MinerError::HttpServerError {
            url:    url.to_string(),
            status,
        }),
        _ => Ok(()), // 1xx / 3xx – treat as success for uptime purposes
    }
}
