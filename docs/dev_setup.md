# DePIN Uptime Monitor — Developer Setup Guide

> **Who this guide is for:** Engineers contributing to the `depin-miner` CLI —
> building locally, writing features, testing changes, and cutting production releases.

---

## Table of Contents

1. [Workstation Prerequisites](#1-workstation-prerequisites)
2. [Clone and Bootstrap](#2-clone-and-bootstrap)
3. [Project Structure Explained](#3-project-structure-explained)
4. [Understanding the Build System](#4-understanding-the-build-system)
5. [Local Development Workflow](#5-local-development-workflow)
6. [Running a Local Gateway Mock](#6-running-a-local-gateway-mock)
7. [Environment and Config for Dev](#7-environment-and-config-for-dev)
8. [Testing Strategy](#8-testing-strategy)
9. [Code Quality Gates](#9-code-quality-gates)
10. [Benchmarking & Profiling](#10-benchmarking--profiling)
11. [Adding a New Feature — End-to-End Walkthrough](#11-adding-a-new-feature--end-to-end-walkthrough)
12. [Modifying the gRPC Protocol](#12-modifying-the-grpc-protocol)
13. [Release Process — Step by Step](#13-release-process--step-by-step)
14. [CI/CD Pipeline Reference](#14-cicd-pipeline-reference)
15. [Debugging Production Issues](#15-debugging-production-issues)
16. [Architecture Decision Records](#16-architecture-decision-records)

---

## 1. Workstation Prerequisites

Install the following before cloning the repo.

### Rust Toolchain

```bash
# Install rustup (manages Rust versions)
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
source "$HOME/.cargo/env"

# Install the stable channel + useful components
rustup toolchain install stable
rustup component add clippy rustfmt rust-analyzer

# Verify
rustc --version    # rustc 1.79.0 (129f3b996 2024-06-10) or newer
cargo --version    # cargo 1.79.0
```

### Protocol Buffers Compiler

Required by `build.rs` which calls `tonic-build` to compile `proto/monitor.proto`.

```bash
# macOS
brew install protobuf

# Ubuntu / Debian
sudo apt-get update && sudo apt-get install -y protobuf-compiler

# Arch Linux
sudo pacman -S protobuf

# Windows (Chocolatey)
choco install protoc

# Verify (must be 3.x or 4.x)
protoc --version    # libprotoc 3.21.x or 27.x
```

### Additional Tools

```bash
# cargo-watch — auto-rebuild on file save
cargo install cargo-watch

# cargo-audit — scan dependencies for known CVEs
cargo install cargo-audit

# cargo-deny — license + advisory checks
cargo install cargo-deny

# cargo-nextest — faster parallel test runner
cargo install cargo-nextest

# cargo-flamegraph — CPU profiling (Linux / macOS)
cargo install flamegraph

# cargo-bloat — analyze binary size contributors
cargo install cargo-bloat
```

### Optional but Recommended

```bash
# grpcurl — test gRPC endpoints from the command line
# macOS
brew install grpcurl

# Linux
curl -Lo grpcurl.tar.gz \
  https://github.com/fullstorydev/grpcurl/releases/latest/download/grpcurl_linux_x86_64.tar.gz
tar -xzf grpcurl.tar.gz && sudo mv grpcurl /usr/local/bin/

# tokio-console — live async task debugger
cargo install --locked tokio-console
```

---

## 2. Clone and Bootstrap

```bash
# Clone
git clone git@github.com:yourorg/depin-miner.git
cd depin-miner

# Run the first build — this compiles proto and downloads all crates
# Expect 2–5 minutes on first run (crate compilation)
cargo build

# Confirm everything compiled
cargo run -- --help

# Run the test suite
cargo nextest run
```

You should see output ending with:

```
    Finished `dev` profile [optimized + debuginfo] target(s) in 42.3s
     Running `target/debug/depin-miner`
INFO depin_miner: DePIN Uptime Monitor starting ...
```

---

## 3. Project Structure Explained

```
depin-miner/
│
├── Cargo.toml             Workspace manifest: all dependencies and release profile
├── Cargo.lock             Pinned dependency tree — ALWAYS commit this file
├── build.rs               Proto compilation: calls tonic-build on proto/monitor.proto
│                          Runs automatically before every cargo build
│
├── proto/
│   └── monitor.proto      Single source of truth for the gRPC protocol
│                          Edit this to add new message fields or RPCs
│
├── src/
│   ├── main.rs            Entry point:
│   │                        1. Load MinerConfig
│   │                        2. Init tracing subscriber
│   │                        3. Build WorkerContext (shared DNS + TLS state)
│   │                        4. Start Scheduler (returns channel handles)
│   │                        5. Start StreamManager (gRPC connection loop)
│   │                        6. Block on SIGTERM / SIGINT
│   │
│   ├── config.rs          Three-layer config loading (file → env → defaults)
│   │                      Ed25519 identity key: load existing or generate new
│   │                      All config structs: MinerConfig, NetworkConfig, etc.
│   │
│   ├── error.rs           MinerError enum — 18 variants across failure boundaries
│   │                      kind_tag() → machine-readable string for wire format
│   │                      is_transient() → retry eligibility
│   │
│   ├── engine/
│   │   ├── mod.rs
│   │   ├── scheduler.rs   Bounded concurrency:
│   │   │                    mpsc::channel decouples stream from worker pool
│   │   │                    Arc<Semaphore> enforces max_concurrency hard cap
│   │   │                    OwnedSemaphorePermit auto-released on task end
│   │   │
│   │   └── worker.rs      4-phase latency probe engine:
│   │                        Phase 1: DNS  (hickory-resolver)
│   │                        Phase 2: TCP  (tokio TcpStream)
│   │                        Phase 3: TLS  (tokio-rustls)
│   │                        Phase 4: TTFB (hyper HTTP/1.1)
│   │                        All phases wrapped in tokio::time::timeout
│   │
│   ├── network/
│   │   ├── mod.rs
│   │   └── stream.rs      gRPC lifecycle:
│   │                        Reconnection loop with Full Jitter backoff
│   │                        Heartbeat task (Ping every N seconds)
│   │                        receive_loop: tokio::select! over inbound + result_rx
│   │                        GracefulShutdown handling
│   │
│   ├── types/
│   │   ├── mod.rs
│   │   └── metrics.rs     In-process telemetry schema:
│   │                        LatencyPhases { dns, tcp, tls, ttfb, total: Duration }
│   │                        ProbeMetrics (success or failure result)
│   │                        into_proto() converts to ProbeResult protobuf message
│   │
│   └── generated/
│       └── monitor.rs     AUTO-GENERATED by build.rs — do not edit manually
│                          Regenerated on every cargo build
│                          Contains: MonitorServiceClient + all proto message types
│
├── miner.toml             Default runtime configuration with inline documentation
├── .env.sample            All MINER__ environment variables with descriptions
├── Dockerfile             2-stage build: cargo build release → Debian slim runtime
├── .github/
│   └── workflows/
│       ├── ci.yml         Pull request checks (fmt, clippy, test, audit)
│       └── release.yml    Tag-triggered cross-compilation + GitHub Release upload
└── deny.toml              cargo-deny: license allowlist + advisory bans
```

---

## 4. Understanding the Build System

### Proto compilation (build.rs)

Every `cargo build` automatically re-runs `build.rs` if `proto/monitor.proto`
has changed. It calls `tonic_build::configure()` which:

1. Parses `monitor.proto` with the embedded protoc compiler.
2. Generates `src/generated/monitor.rs` containing typed Rust structs and
   the `MonitorServiceClient`.
3. `main.rs` includes this with:
   ```rust
   include!(concat!(env!("OUT_DIR"), "/monitor.rs"));
   ```

If you add a field to the proto, the generated structs update automatically
on the next build.

### Cargo profiles

| Command | Profile | Optimisations | Use for |
|---------|---------|---------------|---------|
| `cargo build` | `dev` | opt-level=1, debug symbols | Daily development |
| `cargo test` | `test` | opt-level=0, debug symbols | Running tests |
| `cargo build --release` | `release` | LTO, codegen-units=1, stripped | Release artifacts |

The `release` profile produces an 8–12 MB binary. Compile time is ~3 minutes
on a modern laptop due to `lto = true` and `codegen-units = 1`.

---

## 5. Local Development Workflow

### Watch mode — auto-rebuild on save

```bash
# Rebuild and run on every file change
cargo watch -x 'run'

# Run only clippy on every change (faster feedback than full build)
cargo watch -x 'clippy -- -D warnings'

# Run tests on every change
cargo watch -x 'nextest run'
```

### Daily dev cycle

```bash
# 1. Pull latest main
git checkout main && git pull

# 2. Create a feature branch
git checkout -b feat/add-http2-probing

# 3. Make changes — the watch loop keeps you fast
cargo watch -x 'clippy -- -D warnings'

# 4. Run tests before committing
cargo nextest run

# 5. Format code
cargo fmt --all

# 6. Check for security advisories
cargo audit

# 7. Commit with conventional commit message
git add -p
git commit -m "feat(worker): add HTTP/2 probe support via hyper"

# 8. Push and open PR
git push -u origin feat/add-http2-probing
```

### Build and run the dev binary

```bash
# Build dev binary
cargo build

# Run with a dev config
MINER__NETWORK__GATEWAY_ADDR="http://localhost:9090" \
MINER__NETWORK__TLS_ENABLED="false" \
MINER__LOGGING__FILTER="depin_miner=debug" \
./target/debug/depin-miner
```

---

## 6. Running a Local Gateway Mock

You need a local gRPC server to develop against without hitting production.

### Option A — grpcurl stub (quick smoke test)

```bash
# Check what your binary sends on startup
grpcurl -plaintext -proto proto/monitor.proto \
  -d '{}' localhost:9090 monitor.v1.MonitorService/JobStream
```

### Option B — Go mock server (recommended)

Create a minimal Go server that accepts your stream and sends test batches:

```bash
# In a separate directory
mkdir -p /tmp/mock-gateway && cd /tmp/mock-gateway

cat > go.mod << 'EOF'
module mock-gateway
go 1.22
require google.golang.org/grpc v1.64.0
require google.golang.org/protobuf v1.34.0
EOF

# Copy the proto file
cp /path/to/depin-miner/proto/monitor.proto .

# Generate Go stubs
protoc --go_out=. --go-grpc_out=. monitor.proto

# Run with: go run main.go
```

### Option C — Tokio integration test server (in-process)

For unit and integration tests use the in-process approach:

```rust
// tests/integration/stream_test.rs
#[tokio::test]
async fn test_miner_register_sent_on_connect() {
    let (tx, mut rx) = tokio::sync::mpsc::channel(16);
    // Spin up a mock tonic server on a random port
    // Assert MinerRegister is received as first message
    // Send a JobBatch and assert ProbeResults come back
}
```

---

## 7. Environment and Config for Dev

Copy the sample env file:

```bash
cp .env.sample .env
```

Edit `.env` for local development. Uncomment the Local Development block:

```bash
MINER__NETWORK__GATEWAY_ADDR=http://localhost:9090
MINER__NETWORK__TLS_ENABLED=false
MINER__IDENTITY_KEY_PATH=dev-identity.key
MINER__REGION=US
MINER__SCHEDULER__MAX_CONCURRENCY=4
MINER__WORKER__DEFAULT_PROBE_TIMEOUT_MS=5000
MINER__LOGGING__FILTER=depin_miner=debug,hyper=warn,rustls=warn
MINER__LOGGING__JSON=false
```

The daemon auto-loads `.env` on startup via `dotenvy::dotenv()`.

**Never commit `.env`** — it is in `.gitignore`.
Commit `.env.sample` with every new variable you add.

---

## 8. Testing Strategy

### Unit tests (inline)

Each module has `#[cfg(test)]` blocks testing pure logic:

```bash
cargo nextest run --lib
```

Key areas to unit test:
- `error.rs` — `kind_tag()` returns correct strings for every variant
- `config.rs` — default values, env override parsing
- `network/stream.rs` — `backoff_delay()` stays within bounds
- `engine/worker.rs` — `classify_status()` maps all HTTP codes correctly
- `types/metrics.rs` — `into_proto()` converts Duration to microseconds correctly

Example unit test pattern:

```rust
// In src/engine/worker.rs at the bottom
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classify_status_2xx_is_ok() {
        for code in [200u16, 201, 204, 299] {
            assert!(classify_status("https://example.com", code).is_ok(),
                "Expected {code} to be Ok");
        }
    }

    #[test]
    fn classify_status_403_is_ddos() {
        let err = classify_status("https://example.com", 403).unwrap_err();
        assert!(matches!(err, MinerError::TargetDdosProtectionTriggered { .. }));
    }

    #[test]
    fn classify_status_500_is_server_error() {
        let err = classify_status("https://example.com", 500).unwrap_err();
        assert!(matches!(err, MinerError::HttpServerError { .. }));
    }
}
```

### Integration tests

```bash
# Run all tests including integration
cargo nextest run

# Run only integration tests
cargo nextest run --test '*'

# Run a specific test
cargo nextest run test_backoff_jitter_within_bounds
```

### End-to-end test against staging

```bash
MINER__NETWORK__GATEWAY_ADDR="https://gateway.staging.yourorg.io:443" \
MINER__IDENTITY_KEY_PATH="dev-identity.key" \
MINER__LOGGING__FILTER="depin_miner=debug" \
cargo run
```

Watch for `Received JobBatch` and `Phase 4 – TTFB measured` in the logs to
confirm the full round-trip is working.

---

## 9. Code Quality Gates

All of these must pass before merging a PR.

### Format

```bash
# Check (CI)
cargo fmt --all -- --check

# Fix
cargo fmt --all
```

### Clippy — zero warnings policy

```bash
# Must produce zero warnings
cargo clippy --all-targets --all-features -- -D warnings

# Common fixes:
# unused import      → remove the use statement
# needless_pass_by_ref → use &self correctly
# match_wildcard_for_single_variants → be explicit
```

### Dependency security audit

```bash
cargo audit

# Update advisories database
cargo audit --fetch

# Output example (all clear):
# Crates.io database fetched
# Crates scanned: 187
# No vulnerable packages found
```

### License and advisory check

```bash
# Uses deny.toml for configuration
cargo deny check

# deny.toml controls:
# - allowed licenses (MIT, Apache-2.0, ISC, BSD-2-Clause, BSD-3-Clause)
# - banned crates (openssl — use rustls instead)
# - crate duplication thresholds
```

### Test coverage

```bash
# Install llvm-cov
rustup component add llvm-tools-preview
cargo install cargo-llvm-cov

# Run with coverage
cargo llvm-cov nextest --html
# Open target/llvm-cov/html/index.html in browser

# Coverage targets:
# src/error.rs         → 95%+  (every variant and method)
# src/engine/worker.rs → 80%+  (all phase paths)
# src/config.rs        → 70%+  (load, default, identity gen)
```

---

## 10. Benchmarking & Profiling

### Benchmark latency-critical paths

```bash
# Add criterion to Cargo.toml dev-dependencies, then:
cargo bench

# Targets to benchmark:
# - backoff_delay() under tight loop
# - ProbeMetrics::into_proto() serialisation
# - LatencyPhases::as_micros() conversion
```

### CPU flame graph (Linux)

```bash
# Build with debug symbols in release profile
cargo build --release

# Record a 30-second profile while the miner runs
sudo cargo flamegraph -- 2>/dev/null
# Opens flamegraph.svg in browser

# Or use perf directly:
sudo perf record -g ./target/release/depin-miner &
sleep 30 && sudo perf report
```

### Memory profiling with heaptrack

```bash
# Install heaptrack
sudo apt-get install heaptrack

# Profile
heaptrack ./target/release/depin-miner
heaptrack_gui heaptrack.depin-miner.*.gz
```

### Binary size analysis

```bash
cargo bloat --release --crates

# Example output:
# File   .text   Size      Crate
# 28.3%  34.5%   3.1MiB   hyper
# 14.2%  17.3%   1.5MiB   rustls
# 12.1%  14.7%   1.3MiB   hickory_resolver
#  8.9%  10.8%   0.9MiB   tonic

# To further reduce binary size, consider:
# - cargo build --release -Z build-std=std,panic_abort
# - upx compression (trades startup time for download size)
```

### tokio-console (async task inspector)

```bash
# Add to Cargo.toml [dev-dependencies]:
# console-subscriber = "0.3"
#
# Add to main.rs (dev only):
# console_subscriber::init();

# Then run:
tokio-console

# Shows: live task list, poll counts, blocked tasks, waker stats
```

---

## 11. Adding a New Feature — End-to-End Walkthrough

Example: adding **HTTP/2 probe support** as an alternative to HTTP/1.1 TTFB.

### Step 1 — Update the proto (if needed)

```protobuf
// In proto/monitor.proto, add to Job message:
bool prefer_http2 = 7;   // hint to worker: try HTTP/2 if available

// Add to ProbeResult:
bool used_http2 = 15;    // confirms whether HTTP/2 was negotiated
```

Run `cargo build` — `src/generated/monitor.rs` regenerates automatically.

### Step 2 — Update the error taxonomy

```rust
// In src/error.rs, add if needed:
#[error("HTTP/2 negotiation failed for '{host}': {reason}")]
Http2NegotiationFailed { host: String, reason: String },
```

Add the `kind_tag()` arm:

```rust
MinerError::Http2NegotiationFailed { .. } => "HTTP2_NEG_FAILED",
```

### Step 3 — Update the types schema

```rust
// In src/types/metrics.rs, add to LatencyPhases:
pub used_http2: bool,

// Update into_proto():
used_http2: self.latency.used_http2,
```

### Step 4 — Implement in the worker

```rust
// In src/engine/worker.rs
// Add prefer_http2 to JobDescriptor
pub prefer_http2: bool,

// In execute_phases(), branch on prefer_http2
if descriptor.prefer_http2 {
    // Use hyper HTTP/2 via hyper_util::client
} else {
    // Existing HTTP/1.1 path
}
```

### Step 5 — Update the scheduler

```rust
// In src/engine/scheduler.rs, add to IncomingJob:
pub prefer_http2: bool,

// In the proto → IncomingJob conversion:
prefer_http2: j.prefer_http2,

// Pass through to JobDescriptor:
prefer_http2: job.prefer_http2,
```

### Step 6 — Write tests

```rust
#[tokio::test]
async fn http2_probe_returns_used_http2_true() { ... }

#[tokio::test]
async fn http2_probe_falls_back_to_http1_on_negotiation_failure() { ... }
```

### Step 7 — Update config if needed

If the feature needs a config toggle, add it to `WorkerConfig` in `config.rs`
and document it in `miner.toml` and `.env.sample`.

### Step 8 — Open the PR

```bash
cargo fmt --all
cargo clippy --all-targets -- -D warnings
cargo nextest run
cargo audit
git add -p && git commit -m "feat(worker): add HTTP/2 probe support (prefer_http2)"
git push -u origin feat/http2-probing
```

---

## 12. Modifying the gRPC Protocol

Protocol changes must be **backward compatible** for rolling deploys where
miners and gateways may briefly run different versions.

### Safe changes (fully backward compatible)

```protobuf
// ADD new optional fields at the end of a message
// proto3: all fields are optional by default
message ProbeResult {
  // ... existing fields ...
  uint64 body_bytes = 15;    // new — old miners send 0, gateway handles gracefully
}

// ADD new message types
message BatchAck { ... }

// ADD new RPC methods to the service
rpc Diagnostics(DiagRequest) returns (DiagResponse);
```

### Breaking changes (require coordinated deploy)

```
⚠ NEVER do these without a version bump and coordinated gateway + miner deploy:
  - Rename a field
  - Remove a field
  - Change a field number
  - Change a field type
  - Remove a message type used in an existing RPC
```

### Version bump process

```
1. Add the new proto fields / messages.
2. Increment the go_package path: monitor/v1 → monitor/v2
3. Update the package declaration: package monitor.v1 → monitor.v2
4. Update build.rs to compile the new package.
5. Deploy the Go gateway with v2 support first (it must support both v1 and v2).
6. Roll out the new miner binary to nodes.
7. Once all nodes are on v2, deprecate v1 support in the gateway.
```

### After any proto change

```bash
# Regenerate Rust code
touch proto/monitor.proto
cargo build

# Regenerate Go stubs (run in the gateway repo)
protoc --go_out=. --go-grpc_out=. proto/monitor.proto
```

---

## 13. Release Process — Step by Step

Follow this process for every production release.

### Pre-release checklist

```
[ ] All CI checks pass on main branch
[ ] cargo audit reports no vulnerabilities
[ ] cargo deny check passes
[ ] CHANGELOG.md updated with new version entry
[ ] Version bumped in Cargo.toml
[ ] Any new miner.toml / .env.sample fields documented
[ ] Breaking changes documented if any
[ ] Tested against staging gateway for at least 30 minutes
```

### Step 1 — Bump the version

```bash
git checkout main && git pull

# Edit Cargo.toml — change version field
# version = "0.1.0"  →  version = "0.2.0"
vim Cargo.toml

# Update Cargo.lock
cargo build

# Update CHANGELOG.md
cat >> CHANGELOG.md << 'EOF'

## [0.2.0] — 2024-07-15

### Added
- HTTP/2 probe support via `prefer_http2` job field
- `GracefulShutdown` message handling in stream.rs

### Fixed
- TLS connector now reuses root store across workers (was rebuilding per-probe)

### Changed
- Default `max_concurrency` raised from 8 to 12 for cloud nodes
EOF

git add Cargo.toml Cargo.lock CHANGELOG.md
git commit -m "chore: bump version to 0.2.0"
git push origin main
```

### Step 2 — Tag the release

```bash
# Annotated tag with release notes
git tag -a v0.2.0 -m "Release v0.2.0

- HTTP/2 probe support
- GracefulShutdown handling
- TLS root store reuse fix"

git push origin v0.2.0
```

Pushing the tag triggers the `release.yml` CI workflow automatically.

### Step 3 — CI cross-compiles all targets

The `release.yml` workflow builds for all supported platforms in parallel:

```yaml
# .github/workflows/release.yml (reference)
strategy:
  matrix:
    include:
      - target: x86_64-unknown-linux-gnu
        os:     ubuntu-latest
        name:   depin-miner-linux-x86_64

      - target: aarch64-unknown-linux-gnu
        os:     ubuntu-latest
        name:   depin-miner-linux-aarch64

      - target: x86_64-apple-darwin
        os:     macos-latest
        name:   depin-miner-macos-x86_64

      - target: aarch64-apple-darwin
        os:     macos-latest
        name:   depin-miner-macos-aarch64

      - target: x86_64-pc-windows-msvc
        os:     windows-latest
        name:   depin-miner-windows-x86_64.exe
```

Each job:
1. Installs the cross-compile target: `rustup target add <target>`
2. Builds: `cargo build --release --target <target>`
3. Strips the binary: `strip` or `llvm-strip`
4. Uploads to the GitHub Release as an artifact.

### Step 4 — Generate checksums

```yaml
# In release.yml, after all matrix jobs:
- name: Generate checksums
  run: |
    sha256sum depin-miner-* > checksums.txt
    cat checksums.txt
- name: Upload checksums
  uses: actions/upload-release-asset@v1
  with:
    asset_path: checksums.txt
    asset_name: checksums.txt
```

### Step 5 — Publish the Docker image

```yaml
# In release.yml:
- name: Build and push Docker image
  uses: docker/build-push-action@v5
  with:
    push: true
    tags: |
      ghcr.io/yourorg/depin-miner:latest
      ghcr.io/yourorg/depin-miner:0.2.0
    platforms: linux/amd64,linux/arm64
```

### Step 6 — Post-release verification

```bash
# Confirm GitHub Release page shows all binaries and checksums
# Confirm Docker image is available
docker pull ghcr.io/yourorg/depin-miner:0.2.0
docker run --rm ghcr.io/yourorg/depin-miner:0.2.0 --version

# Test the download + checksum flow from scratch
curl -Lo /tmp/depin-miner \
  https://github.com/yourorg/depin-miner/releases/latest/download/depin-miner-linux-x86_64
curl -sL https://github.com/yourorg/depin-miner/releases/latest/download/checksums.txt \
  | sha256sum --check --ignore-missing
# Expected: depin-miner: OK

# Notify community (Discord, Twitter, dashboard banner)
```

### Step 7 — Deploy to canary nodes

Before forcing all 10 000 nodes to update:

```bash
# Roll out to 1% of nodes via gateway feature flag
# Monitor for 30 minutes:
#   - No error spike in Datadog
#   - ProbeResult success rate stays above 95%
#   - No INTERNAL_ERROR or STREAM_DEAD spike

# Roll out to 10%, then 50%, then 100% over 24 hours
```

---

## 14. CI/CD Pipeline Reference

### Pull Request checks (ci.yml)

Triggered on every PR to `main` and on every push to a PR branch.

```
Job: check
  cargo check --all-targets --all-features

Job: fmt
  cargo fmt --all -- --check

Job: clippy
  cargo clippy --all-targets --all-features -- -D warnings

Job: test
  cargo nextest run --all-features

Job: audit
  cargo audit --deny warnings

Job: deny
  cargo deny check

Job: proto-up-to-date
  # Regenerate proto and fail if generated/monitor.rs changed
  # This catches devs who edit generated code directly
  cargo build
  git diff --exit-code src/generated/
```

All jobs must be green before a PR can be merged.

### Release pipeline (release.yml)

Triggered by pushing a tag matching `v*.*.*`.

```
Job: validate-version
  # Confirm Cargo.toml version matches the tag

Job: cross-compile (matrix × 5 targets)
  # Build → strip → upload artifact

Job: checksums
  # Download all artifacts, sha256sum, upload checksums.txt

Job: docker
  # Multi-arch Docker build + push to GHCR

Job: github-release
  # Create the GitHub Release with all artifacts and release notes from CHANGELOG.md

Job: notify
  # Post to Discord webhook with release summary
```

### Branch protection rules (set in GitHub → Settings → Branches)

```
Branch: main
  ✓ Require a pull request before merging
  ✓ Require all status checks to pass (check, fmt, clippy, test, audit, deny)
  ✓ Require at least 1 approval
  ✓ Dismiss stale pull request approvals when new commits are pushed
  ✓ Require linear history (no merge commits — rebase only)
  ✓ Include administrators
```

---

## 15. Debugging Production Issues

### Reproduce a field failure locally

```bash
# Pull the exact version running in production
git checkout v0.2.0

# Build with debug symbols (even for release profile)
RUSTFLAGS="-g" cargo build --release

# Set the same env the failing node has
MINER__REGION=SG \
MINER__NETWORK__GATEWAY_ADDR="https://gateway.yourorg.io:443" \
MINER__LOGGING__FILTER="depin_miner=trace" \
./target/release/depin-miner
```

### Increase log verbosity on a live node (no restart)

The miner does not support hot log-level changes, but with systemd you can
temporarily override it:

```bash
# Override for this session only
sudo systemctl set-environment \
  MINER__LOGGING__FILTER="depin_miner=trace,hyper=debug"

sudo systemctl restart depin-miner
sudo journalctl -u depin-miner -f

# Revert after investigation
sudo systemctl unset-environment MINER__LOGGING__FILTER
sudo systemctl restart depin-miner
```

### Common error patterns and root causes

| Log message | Root cause | Fix |
|-------------|-----------|-----|
| `StreamDead: gRPC status Unavailable` | Gateway restarting or overloaded | Automatic — backoff reconnects |
| `DnsResolutionFailed` on many targets | Node's DNS resolver degraded | Check `/etc/resolv.conf`, try `8.8.8.8` |
| `TtfbTimeout` on specific target | Target server is slow or down | Expected — reported as probe failure |
| `TargetDdosProtectionTriggered` | CDN blocking residential IPs | Report target to platform team |
| `SemaphoreClosed` | Daemon shutting down | Normal during SIGTERM |
| `ExecutionDropped` | Channel closed on shutdown | Normal during SIGTERM |
| `IdentityKeyError: exactly 32 bytes` | Corrupted identity.key | Restore from backup |

### Decode a node ID from an identity key file

```bash
# Print the 32-byte seed as hex (the private key — keep secret)
xxd -l 32 -c 32 /opt/depin-miner/data/identity.key

# The node_id shown in logs is the Ed25519 PUBLIC key (derived from seed)
# It is safe to share for support tickets
```

### Enable tokio-console for async debugging

```toml
# In Cargo.toml [dev-dependencies] only:
console-subscriber = "0.3"
```

```rust
// In main.rs, wrap with #[cfg(debug_assertions)]:
#[cfg(debug_assertions)]
console_subscriber::init();
```

```bash
# Run the daemon in dev mode
cargo run

# In a second terminal
tokio-console   # connects to localhost:6669
```

---

## 16. Architecture Decision Records

### ADR-001 — Why hyper directly instead of reqwest for probing

**Status:** Accepted

**Context:** We need microsecond-precision phase isolation across DNS, TCP, TLS,
and TTFB. `reqwest` is an excellent high-level client but it manages connection
pooling, redirects, and TLS internally with no hooks for per-phase timing.

**Decision:** Use four separate libraries with explicit `Instant` timestamps at
each phase boundary: `hickory-resolver` → `tokio::net::TcpStream` →
`tokio-rustls` → `hyper` HTTP/1.1.

**Consequences:** More code in `worker.rs`. The `reqwest` client is kept for
non-phased utility requests (future feature: batch pre-fetch). Each new HTTP
version (HTTP/2) requires an additional code path.

---

### ADR-002 — Why Full Jitter backoff instead of plain exponential

**Status:** Accepted

**Context:** If the gateway has a rolling restart, thousands of nodes reconnect
simultaneously. Plain exponential backoff without jitter causes coordinated
"storms" at each power-of-two interval.

**Decision:** Full Jitter: `delay = random(0, min(cap, base × 2^attempt))`.
Source: [AWS Architecture Blog — Exponential Backoff and Jitter](https://aws.amazon.com/blogs/architecture/exponential-backoff-and-jitter/).

**Consequences:** Average reconnect time is higher than decorrelated jitter but
it produces the most uniform load distribution on the gateway.

---

### ADR-003 — Why OwnedSemaphorePermit instead of manual release

**Status:** Accepted

**Context:** If a worker panics or is cancelled mid-probe, the semaphore slot
must be released or the pool deadlocks over time.

**Decision:** Move the `OwnedSemaphorePermit` into the spawned task as `_permit`.
Rust's `Drop` semantics guarantee release on any exit path (normal return, panic,
cancellation). No `finally` block, no manual call, no risk of leak.

**Consequences:** The permit lifetime is tied to the task. This is the idiomatic
Tokio pattern and is safe even in the presence of `tokio::select!` cancellation.

---

### ADR-004 — Why compiled-in WebPKI root store instead of system certs

**Status:** Accepted

**Context:** Probing happens on diverse hardware: Raspberry Pi, old Ubuntu,
Windows, macOS. System certificate bundles vary in staleness, location, and
format. `/etc/ssl/certs/` may not exist on minimal Docker images.

**Decision:** Use `webpki-roots` crate which embeds Mozilla's root CA bundle
at compile time. The binary is self-contained and behaves identically on all
platforms.

**Consequences:** Root store updates require a binary release. This is
acceptable — major CA changes are rare and we release frequently anyway.

---

> **Questions?** Post in `#miner-dev` on Discord or open a GitHub Discussion.
> For security issues, email security@yourorg.io — do not open a public issue.
