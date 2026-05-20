//! Output telemetry schema.
//!
//! `ProbeMetrics` is the in-process representation of a single probe's results.
//! It is converted into the protobuf `ProbeResult` message before transmission.

use std::time::Duration;

use chrono::Utc;
use serde::{Deserialize, Serialize};

use crate::error::MinerError;

/// The four distinct network phases measured for every HTTP/S probe.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct LatencyPhases {
    /// Time spent in `getaddrinfo` / DNS recursive lookup.
    pub dns: Duration,

    /// Time from `connect()` syscall until the kernel completes the 3-way
    /// TCP handshake (SYN + SYN-ACK + ACK).
    pub tcp: Duration,

    /// Duration of the TLS ClientHello → Finished exchange.
    /// Zero for plain HTTP connections.
    pub tls: Duration,

    /// Interval from sending the HTTP request line until the first byte of the
    /// HTTP response status line is received.
    pub ttfb: Duration,

    /// End-to-end wall-clock duration including all phases above plus any
    /// response body drain time.
    pub total: Duration,
}

impl LatencyPhases {
    /// All phases expressed in microseconds (u64) for wire serialisation.
    pub fn as_micros(&self) -> PhaseMicros {
        PhaseMicros {
            dns_us:   self.dns.as_micros()   as u64,
            tcp_us:   self.tcp.as_micros()   as u64,
            tls_us:   self.tls.as_micros()   as u64,
            ttfb_us:  self.ttfb.as_micros()  as u64,
            total_us: self.total.as_micros() as u64,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
pub struct PhaseMicros {
    pub dns_us:   u64,
    pub tcp_us:   u64,
    pub tls_us:   u64,
    pub ttfb_us:  u64,
    pub total_us: u64,
}

/// Complete result of a single uptime probe job.
///
/// Successful probes populate `latency` and `status_code`; failed probes
/// populate `error`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProbeMetrics {
    /// Opaque job identifier received from the gateway.
    pub job_id: String,

    /// Opaque batch identifier received from the gateway.
    pub batch_id: String,

    /// This node's hex-encoded Ed25519 public key.
    pub node_id: String,

    /// Fully qualified URL that was probed.
    pub target_url: String,

    /// Whether the probe is considered successful.
    ///
    /// A probe is successful iff:
    ///   - All four network phases completed without error.
    ///   - The HTTP status code is in the 2xx range.
    pub success: bool,

    /// HTTP response status code (0 if no response was received).
    pub status_code: u16,

    /// Per-phase latency breakdown.  All durations are zero on total failure.
    pub latency: LatencyPhases,

    /// Set when `success == false`.
    pub error: Option<ProbeError>,

    /// Unix epoch milliseconds at which the probe was *dispatched* (not completed).
    pub timestamp_ms: u64,
}

/// Structured failure payload carried inside `ProbeMetrics`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProbeError {
    /// Short machine-readable tag from [`MinerError::kind_tag`].
    pub kind: String,

    /// Human-readable description.
    pub message: String,
}

impl ProbeMetrics {
    /// Construct a successful metrics record.
    pub fn success(
        job_id: impl Into<String>,
        batch_id: impl Into<String>,
        node_id: impl Into<String>,
        target_url: impl Into<String>,
        status_code: u16,
        latency: LatencyPhases,
    ) -> Self {
        Self {
            job_id: job_id.into(),
            batch_id: batch_id.into(),
            node_id: node_id.into(),
            target_url: target_url.into(),
            success: true,
            status_code,
            latency,
            error: None,
            timestamp_ms: Utc::now().timestamp_millis() as u64,
        }
    }

    /// Construct a failure metrics record from a [`MinerError`].
    pub fn failure(
        job_id: impl Into<String>,
        batch_id: impl Into<String>,
        node_id: impl Into<String>,
        target_url: impl Into<String>,
        partial_latency: LatencyPhases,
        err: &MinerError,
    ) -> Self {
        Self {
            job_id: job_id.into(),
            batch_id: batch_id.into(),
            node_id: node_id.into(),
            target_url: target_url.into(),
            success: false,
            status_code: 0,
            latency: partial_latency,
            error: Some(ProbeError {
                kind:    err.kind_tag().to_string(),
                message: err.to_string(),
            }),
            timestamp_ms: Utc::now().timestamp_millis() as u64,
        }
    }

    /// Convert to the protobuf wire message.
    ///
    /// This lives here rather than in `stream.rs` to keep the types module
    /// self-contained.
    pub fn into_proto(self) -> crate::generated::monitor::ProbeResult {
        use crate::generated::monitor::ProbeResult;
        let micros = self.latency.as_micros();
        ProbeResult {
            job_id:       self.job_id,
            batch_id:     self.batch_id,
            node_id:      self.node_id,
            target_url:   self.target_url,
            success:      self.success,
            status_code:  self.status_code as u32,
            dns_us:       micros.dns_us,
            tcp_us:       micros.tcp_us,
            tls_us:       micros.tls_us,
            ttfb_us:      micros.ttfb_us,
            total_us:     micros.total_us,
            error_kind:   self.error.as_ref().map(|e| e.kind.clone()).unwrap_or_default(),
            error_msg:    self.error.map(|e| e.message).unwrap_or_default(),
            timestamp_ms: self.timestamp_ms,
        }
    }
}
