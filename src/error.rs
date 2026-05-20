use thiserror::Error;

/// Unified, strongly-typed error taxonomy for the DePIN miner daemon.
///
/// Each variant represents a distinct failure boundary so that the scheduler
/// and result reporter can make informed routing decisions (e.g., retry,
/// report DDoS protection, drop the result) without parsing string messages.
#[derive(Debug, Error)]
pub enum MinerError {
    // ── gRPC / Stream layer ────────────────────────────────────────────────

    /// The bi-directional gRPC stream was closed by the remote gateway or
    /// dropped due to a network interruption.  The reconnection engine will
    /// attempt to re-establish it with exponential backoff.
    #[error("gRPC stream is dead or was closed by the gateway: {0}")]
    StreamDead(String),

    /// The initial gRPC connection to the gateway could not be established
    /// within the configured dial timeout.
    #[error("gateway connection timed out after {timeout_ms}ms: {reason}")]
    GatewayConnectTimeout { timeout_ms: u64, reason: String },

    /// TLS handshake with the gateway failed (certificate, SNI, protocol mismatch).
    #[error("gateway TLS handshake failed: {0}")]
    GatewayTlsError(String),

    // ── Job dispatch / scheduler layer ────────────────────────────────────

    /// A job was dropped because the internal MPSC channel receiver was
    /// closed, usually because the scheduler shut down.
    #[error("job execution dropped – scheduler channel closed")]
    ExecutionDropped,

    /// A semaphore permit could not be acquired because the scheduler is
    /// shutting down (semaphore closed).
    #[error("concurrency semaphore was closed during shutdown")]
    SemaphoreClosed,

    // ── DNS resolution phase ───────────────────────────────────────────────

    /// The DNS resolver could not map the target hostname to any IP address.
    /// This may indicate a domain that no longer exists, a misconfigured target,
    /// or a transient resolver outage.
    #[error("DNS resolution failed for '{host}': {reason}")]
    DnsResolutionFailed { host: String, reason: String },

    // ── TCP connection phase ───────────────────────────────────────────────

    /// The TCP SYN handshake to the resolved address timed out.  Indicative of
    /// a firewalled port, routing black-hole, or an overloaded server.
    #[error("TCP connection timed out connecting to {addr}: {reason}")]
    ConnectionTimeout { addr: String, reason: String },

    /// The TCP connection was actively refused by the remote host.
    #[error("TCP connection refused by {addr}")]
    ConnectionRefused { addr: String },

    // ── TLS handshake phase ───────────────────────────────────────────────

    /// The TLS/SSL handshake with the target failed (expired certificate,
    /// hostname mismatch, unsupported cipher, etc.).
    #[error("TLS handshake failed for '{host}': {reason}")]
    TlsHandshakeFailed { host: String, reason: String },

    // ── HTTP request / TTFB phase ─────────────────────────────────────────

    /// The HTTP request was sent but no byte of the response arrived before the
    /// per-probe timeout elapsed.
    #[error("time-to-first-byte timeout on '{url}' after {timeout_ms}ms")]
    TtfbTimeout { url: String, timeout_ms: u64 },

    /// The target returned an HTTP 4xx status that is characteristic of bot /
    /// DDoS protection (403, 429, 503 with specific headers, etc.).
    #[error("target '{url}' appears to be behind DDoS protection (HTTP {status})")]
    TargetDdosProtectionTriggered { url: String, status: u16 },

    /// Any other HTTP 4xx client error returned by the target.
    #[error("target '{url}' returned HTTP client error {status}")]
    HttpClientError { url: String, status: u16 },

    /// Any HTTP 5xx server-side error returned by the target.
    #[error("target '{url}' returned HTTP server error {status}")]
    HttpServerError { url: String, status: u16 },

    // ── Config / bootstrap layer ──────────────────────────────────────────

    /// The miner could not load or parse its configuration file / environment.
    #[error("configuration error: {0}")]
    ConfigError(String),

    /// The node identity key file is missing, corrupt, or has invalid
    /// permissions.
    #[error("identity key error: {0}")]
    IdentityKeyError(String),

    // ── Input validation ──────────────────────────────────────────────────

    /// A job was received with a target URL that is not a valid HTTPS/HTTP URL.
    #[error("invalid target host or URL: '{0}'")]
    InvalidHost(String),

    // ── Internal / catch-all ──────────────────────────────────────────────

    /// Wraps any underlying I/O error that does not map to a more specific
    /// variant above.
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    /// Wraps `anyhow::Error` for ad-hoc, non-recoverable internal errors.
    #[error("internal error: {0}")]
    Internal(#[from] anyhow::Error),
}

impl MinerError {
    /// Returns a short, machine-readable ASCII string identifying the error
    /// kind – used as the `error_kind` field in the gRPC `ProbeResult` payload.
    pub fn kind_tag(&self) -> &'static str {
        match self {
            MinerError::StreamDead(_)                       => "STREAM_DEAD",
            MinerError::GatewayConnectTimeout { .. }        => "GW_CONNECT_TIMEOUT",
            MinerError::GatewayTlsError(_)                  => "GW_TLS_ERROR",
            MinerError::ExecutionDropped                     => "EXECUTION_DROPPED",
            MinerError::SemaphoreClosed                     => "SEMAPHORE_CLOSED",
            MinerError::DnsResolutionFailed { .. }          => "DNS_FAILED",
            MinerError::ConnectionTimeout { .. }            => "TCP_TIMEOUT",
            MinerError::ConnectionRefused { .. }            => "TCP_REFUSED",
            MinerError::TlsHandshakeFailed { .. }           => "TLS_FAILED",
            MinerError::TtfbTimeout { .. }                  => "TTFB_TIMEOUT",
            MinerError::TargetDdosProtectionTriggered { .. } => "DDOS_PROTECTION",
            MinerError::HttpClientError { .. }              => "HTTP_4XX",
            MinerError::HttpServerError { .. }              => "HTTP_5XX",
            MinerError::ConfigError(_)                      => "CONFIG_ERROR",
            MinerError::IdentityKeyError(_)                 => "IDENTITY_ERROR",
            MinerError::InvalidHost(_)                      => "INVALID_HOST",
            MinerError::Io(_)                               => "IO_ERROR",
            MinerError::Internal(_)                         => "INTERNAL_ERROR",
        }
    }

    /// Returns `true` if this error is transient and the job *could* be
    /// retried by a different worker without configuration changes.
    pub fn is_transient(&self) -> bool {
        matches!(
            self,
            MinerError::ConnectionTimeout { .. }
                | MinerError::TtfbTimeout { .. }
                | MinerError::HttpServerError { .. }
                | MinerError::DnsResolutionFailed { .. }
        )
    }
}
