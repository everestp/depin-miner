//! Configuration bootstrap plane.
//!
//! Priority chain (highest to lowest):
//!   1. Environment variables (prefixed `MINER_`)
//!   2. Local file `miner.toml` (path overridable via `MINER_CONFIG_PATH`)
//!   3. Compiled-in defaults
//!
//! The node's cryptographic identity is a persistent Ed25519 keypair stored in
//! `identity.key` (raw 64-byte LE representation).  If the file is absent the
//! daemon generates a fresh keypair and writes it to disk.

use std::{
    path::{Path, PathBuf},
    time::Duration,
};

use anyhow::{Context, Result};
use ed25519_dalek::{SigningKey, VerifyingKey};
use serde::{Deserialize, Serialize};
use tracing::{info, warn};

use crate::error::MinerError;

// ─── Top-level configuration ─────────────────────────────────────────────────

/// Full daemon configuration loaded at startup.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct MinerConfig {
    /// Node identity (derived – not stored in file).
    #[serde(skip)]
    pub identity: Option<NodeIdentity>,

    /// Networking settings: gateway address, TLS, timeouts.
    #[serde(default)]
    pub network: NetworkConfig,

    /// Scheduler / concurrency settings.
    #[serde(default)]
    pub scheduler: SchedulerConfig,

    /// Probe worker settings.
    #[serde(default)]
    pub worker: WorkerConfig,

    /// Logging / observability settings.
    #[serde(default)]
    pub logging: LoggingConfig,

    /// Path to the persistent Ed25519 identity key file.
    #[serde(default = "default_key_path")]
    pub identity_key_path: PathBuf,

    /// ISO-3166-1 alpha-2 region code reported to the gateway.
    #[serde(default = "default_region")]
    pub region: String,
}

// ─── Sub-configuration blocks ─────────────────────────────────────────────────

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct NetworkConfig {
    /// Full gRPC gateway address, e.g. `https://gateway.yourorg.io:443`
    #[serde(default = "default_gateway_addr")]
    pub gateway_addr: String,

    /// Whether to use TLS for the gateway connection.
    #[serde(default = "default_true")]
    pub tls_enabled: bool,

    /// Initial reconnection backoff in milliseconds.
    #[serde(default = "default_initial_backoff_ms")]
    pub initial_backoff_ms: u64,

    /// Maximum reconnection backoff cap in milliseconds.
    #[serde(default = "default_max_backoff_ms")]
    pub max_backoff_ms: u64,

    /// Heartbeat ping interval in seconds.
    #[serde(default = "default_heartbeat_secs")]
    pub heartbeat_interval_secs: u64,

    /// Gateway dial timeout in milliseconds.
    #[serde(default = "default_gateway_timeout_ms")]
    pub gateway_connect_timeout_ms: u64,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct SchedulerConfig {
    /// Maximum number of concurrent probe workers.
    #[serde(default = "default_max_concurrency")]
    pub max_concurrency: usize,

    /// Depth of the internal MPSC job channel buffer.
    #[serde(default = "default_channel_buffer")]
    pub channel_buffer: usize,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct WorkerConfig {
    /// Hard per-probe wall-clock timeout (milliseconds).
    /// Jobs arriving with a lower `timeout_ms` honour the job value instead.
    #[serde(default = "default_probe_timeout_ms")]
    pub default_probe_timeout_ms: u64,

    /// Maximum TCP connection pool size per host in the shared reqwest client.
    #[serde(default = "default_pool_max_idle")]
    pub pool_max_idle_per_host: usize,

    /// Connection keep-alive timeout in seconds.
    #[serde(default = "default_keep_alive_secs")]
    pub keep_alive_secs: u64,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct LoggingConfig {
    /// `tracing` filter directive, e.g. `"depin_miner=debug,warn"`.
    #[serde(default = "default_log_filter")]
    pub filter: String,

    /// Emit JSON-structured logs (useful in production / log aggregators).
    #[serde(default)]
    pub json: bool,
}

// ─── Node Identity ───────────────────────────────────────────────────────────

/// The node's cryptographic identity backed by an Ed25519 keypair.
#[derive(Clone)]
pub struct NodeIdentity {
    pub signing_key: SigningKey,
    pub node_id: String, // hex-encoded 32-byte public key
}

impl std::fmt::Debug for NodeIdentity {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NodeIdentity")
            .field("node_id", &self.node_id)
            .finish()
    }
}

impl NodeIdentity {
    pub fn verifying_key(&self) -> VerifyingKey {
        self.signing_key.verifying_key()
    }
}

// ─── Defaults ─────────────────────────────────────────────────────────────────

fn default_key_path() -> PathBuf {
    PathBuf::from("identity.key")
}
fn default_region() -> String {
    "US".to_string()
}
fn default_gateway_addr() -> String {
    "https://gateway.yourorg.io:443".to_string()
}
fn default_true() -> bool {
    true
}
fn default_initial_backoff_ms() -> u64 {
    500
}
fn default_max_backoff_ms() -> u64 {
    30_000
}
fn default_heartbeat_secs() -> u64 {
    15
}
fn default_gateway_timeout_ms() -> u64 {
    10_000
}
fn default_max_concurrency() -> usize {
    8
}
fn default_channel_buffer() -> usize {
    64
}
fn default_probe_timeout_ms() -> u64 {
    10_000
}
fn default_pool_max_idle() -> usize {
    32
}
fn default_keep_alive_secs() -> u64 {
    90
}
fn default_log_filter() -> String {
    "depin_miner=info,warn".to_string()
}

impl Default for NetworkConfig {
    fn default() -> Self {
        Self {
            gateway_addr: default_gateway_addr(),
            tls_enabled: true,
            initial_backoff_ms: default_initial_backoff_ms(),
            max_backoff_ms: default_max_backoff_ms(),
            heartbeat_interval_secs: default_heartbeat_secs(),
            gateway_connect_timeout_ms: default_gateway_timeout_ms(),
        }
    }
}

impl Default for SchedulerConfig {
    fn default() -> Self {
        Self {
            max_concurrency: default_max_concurrency(),
            channel_buffer: default_channel_buffer(),
        }
    }
}

impl Default for WorkerConfig {
    fn default() -> Self {
        Self {
            default_probe_timeout_ms: default_probe_timeout_ms(),
            pool_max_idle_per_host: default_pool_max_idle(),
            keep_alive_secs: default_keep_alive_secs(),
        }
    }
}

impl Default for LoggingConfig {
    fn default() -> Self {
        Self {
            filter: default_log_filter(),
            json: false,
        }
    }
}

// ─── Loader ──────────────────────────────────────────────────────────────────

impl MinerConfig {
    /// Load configuration from file + environment, then bootstrap the node
    /// identity from the key file (generating one if absent).
    pub async fn load() -> Result<Self, MinerError> {
        // Load .env if present (non-fatal if absent).
        let _ = dotenvy::dotenv();

        let config_path = std::env::var("MINER_CONFIG_PATH")
            .unwrap_or_else(|_| "miner.toml".to_string());

        let mut builder = config::Config::builder();

        // Layer 1: file (optional)
        if Path::new(&config_path).exists() {
            builder = builder
                .add_source(config::File::with_name(&config_path).required(false));
        }

        // Layer 2: environment variables prefixed MINER_
        builder = builder.add_source(
            config::Environment::with_prefix("MINER").separator("__"),
        );

        let raw = builder
            .build()
            .map_err(|e| MinerError::ConfigError(e.to_string()))?;

        let mut cfg: MinerConfig = raw
            .try_deserialize()
            .map_err(|e| MinerError::ConfigError(e.to_string()))?;

        // Bootstrap identity key.
        cfg.identity = Some(load_or_create_identity(&cfg.identity_key_path).await?);

        Ok(cfg)
    }

    /// Convenience: timeout as [`Duration`].
    pub fn probe_timeout(&self) -> Duration {
        Duration::from_millis(self.worker.default_probe_timeout_ms)
    }

    /// Returns the node_id string (hex pubkey), panics if identity not loaded.
    pub fn node_id(&self) -> &str {
        self.identity
            .as_ref()
            .expect("identity not initialised")
            .node_id
            .as_str()
    }
}

// ─── Identity helpers ─────────────────────────────────────────────────────────

/// Load the Ed25519 signing key from `path`, or generate + persist a new one.
async fn load_or_create_identity(path: &Path) -> Result<NodeIdentity, MinerError> {
    if path.exists() {
        let bytes = tokio::fs::read(path).await.map_err(|e| {
            MinerError::IdentityKeyError(format!("cannot read key file {:?}: {e}", path))
        })?;

        if bytes.len() != 32 {
            return Err(MinerError::IdentityKeyError(format!(
                "key file {:?} must contain exactly 32 bytes (got {})",
                path,
                bytes.len()
            )));
        }

        let secret: [u8; 32] = bytes.try_into().unwrap();
        let signing_key = SigningKey::from_bytes(&secret);
        let node_id = hex::encode(signing_key.verifying_key().as_bytes());

        info!(node_id = %node_id, "Loaded existing node identity");
        Ok(NodeIdentity { signing_key, node_id })
    } else {
        warn!(path = ?path, "No identity key found – generating a new Ed25519 keypair");
        let mut rng = rand::thread_rng();
        let signing_key = SigningKey::generate(&mut rng);
        let node_id = hex::encode(signing_key.verifying_key().as_bytes());

        // Persist only the 32-byte seed (canonical Ed25519 private scalar).
        tokio::fs::write(path, signing_key.as_bytes())
            .await
            .map_err(|e| {
                MinerError::IdentityKeyError(format!(
                    "cannot write new key to {:?}: {e}",
                    path
                ))
            })?;

        info!(node_id = %node_id, path = ?path, "Generated and persisted new node identity");
        Ok(NodeIdentity { signing_key, node_id })
    }
}
