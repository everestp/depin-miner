# DePIN Uptime Monitor — Production Setup Guide

> **Who this guide is for:** Node runners installing the pre-built miner binary
> on their machine to start earning SPL token rewards.
> No Rust knowledge or build tools required.

---

## Table of Contents

1. [System Requirements](#1-system-requirements)
2. [Download the Binary](#2-download-the-binary)
3. [Verify the Download](#3-verify-the-download)
4. [Create the Miner Directory](#4-create-the-miner-directory)
5. [Configure the Miner](#5-configure-the-miner)
6. [First Run — Generate Your Node Identity](#6-first-run--generate-your-node-identity)
7. [Back Up Your Identity Key](#7-back-up-your-identity-key)
8. [Run as a Background Service](#8-run-as-a-background-service)
   - [Linux — systemd](#linux--systemd)
   - [macOS — launchd](#macos--launchd)
   - [Windows — NSSM Service](#windows--nssm-service)
9. [Docker Installation](#9-docker-installation)
10. [Verify the Miner is Working](#10-verify-the-miner-is-working)
11. [Connect Your Solana Wallet](#11-connect-your-solana-wallet)
12. [Firewall & Port Reference](#12-firewall--port-reference)
13. [Updating the Miner](#13-updating-the-miner)
14. [Uninstalling](#14-uninstalling)
15. [Troubleshooting](#15-troubleshooting)

---

## 1. System Requirements

| Requirement | Minimum | Recommended |
|-------------|---------|-------------|
| Operating System | Linux (x86-64), macOS 12+, Windows 10+ | Ubuntu 22.04 LTS |
| RAM | 256 MB free | 512 MB+ free |
| CPU | Any dual-core | Any quad-core |
| Disk | 50 MB | 100 MB |
| Internet | Stable broadband | 10 Mbps+ with low jitter |
| Uptime | — | 24/7 for maximum rewards |
| Solana Wallet | Required for claiming | Phantom, Solflare, Backpack |

> **Raspberry Pi:** Supported on Pi 4 (1 GB RAM+) running Ubuntu 22.04 arm64.
> Use the `aarch64-unknown-linux-gnu` binary from the release page.

---

## 2. Download the Binary

Go to the [Releases page](https://github.com/yourorg/depin-miner/releases/latest)
and download the binary for your operating system.

Or use the command line:

```bash
# ── Linux x86-64 ──────────────────────────────────────────────────────────────
curl -Lo depin-miner \
  https://github.com/yourorg/depin-miner/releases/latest/download/depin-miner-linux-x86_64
chmod +x depin-miner

# ── Linux ARM64 (Raspberry Pi 4, AWS Graviton, Oracle Ampere) ─────────────────
curl -Lo depin-miner \
  https://github.com/yourorg/depin-miner/releases/latest/download/depin-miner-linux-aarch64
chmod +x depin-miner

# ── macOS (Apple Silicon M1/M2/M3) ───────────────────────────────────────────
curl -Lo depin-miner \
  https://github.com/yourorg/depin-miner/releases/latest/download/depin-miner-macos-aarch64
chmod +x depin-miner

# ── macOS (Intel) ─────────────────────────────────────────────────────────────
curl -Lo depin-miner \
  https://github.com/yourorg/depin-miner/releases/latest/download/depin-miner-macos-x86_64
chmod +x depin-miner

# ── Windows PowerShell ────────────────────────────────────────────────────────
Invoke-WebRequest -Uri `
  "https://github.com/yourorg/depin-miner/releases/latest/download/depin-miner-windows-x86_64.exe" `
  -OutFile "depin-miner.exe"
```

---

## 3. Verify the Download

Every release binary is signed with a SHA-256 checksum.
Always verify before running.

```bash
# Download the checksum file
curl -Lo checksums.txt \
  https://github.com/yourorg/depin-miner/releases/latest/download/checksums.txt

# Verify (Linux / macOS)
sha256sum --check --ignore-missing checksums.txt

# Verify (macOS alternative)
shasum -a 256 -c checksums.txt --ignore-missing

# Expected output:
# depin-miner: OK
```

> ⚠️ **Do not run the binary if the checksum does not match.**
> Download it again or report an issue on GitHub.

---

## 4. Create the Miner Directory

Keep all miner files in one dedicated directory.

```bash
# Linux / macOS
mkdir -p ~/depin-miner
mv depin-miner ~/depin-miner/
cd ~/depin-miner

# Create subdirectory for persistent data
mkdir -p data

# Set safe permissions on the data directory
chmod 700 data
```

Download the default configuration file:

```bash
curl -Lo miner.toml \
  https://github.com/yourorg/depin-miner/releases/latest/download/miner.toml
```

Your directory should look like this:

```
~/depin-miner/
├── depin-miner        ← the binary
├── miner.toml         ← configuration file
└── data/              ← identity key and runtime data (created next step)
```

---

## 5. Configure the Miner

Open `miner.toml` in any text editor and set at minimum these two fields:

```toml
# Your two-letter country code — routes you to relevant monitoring targets
region = "US"

[network]
# The gateway address provided by the platform
gateway_addr = "https://gateway.yourorg.io:443"
```

**Common region codes:**

| Region | Code | Region | Code |
|--------|------|--------|------|
| United States | `US` | Singapore | `SG` |
| United Kingdom | `GB` | Japan | `JP` |
| Germany | `DE` | Australia | `AU` |
| France | `FR` | Canada | `CA` |
| Netherlands | `NL` | Brazil | `BR` |
| India | `IN` | South Korea | `KR` |

**Concurrency tuning** (controls how many websites are probed simultaneously):

```toml
[scheduler]
# Residential PC with 4+ GB RAM
max_concurrency = 8

# Raspberry Pi or very limited hardware
# max_concurrency = 4

# VPS or cloud node with 8 GB RAM
# max_concurrency = 32
```

> Leave all other settings at their defaults unless instructed otherwise.
> The defaults are safe for all hardware classes.

---

## 6. First Run — Generate Your Node Identity

Run the miner once in the foreground to confirm it works and to generate
your permanent node identity key.

```bash
cd ~/depin-miner
./depin-miner
```

You should see output like this:

```
INFO depin_miner::config: No identity key found – generating a new Ed25519 keypair
INFO depin_miner::config: Generated and persisted new node identity
       node_id=a3f2c1d8e5b094f6... path="data/identity.key"
INFO depin_miner: DePIN Uptime Monitor starting
       node_id=a3f2c1d8 gateway=https://gateway.yourorg.io:443 region=US version=1.0.0
INFO depin_miner::network::stream: Connecting to gateway
INFO depin_miner::network::stream: Stream established; entering receive loop
INFO depin_miner::network::stream: Received JobBatch batch_id=uuid job_count=8
```

> If you see `Stream established` the miner is working correctly.
> Press `Ctrl+C` to stop it for now — you will set it up as a background
> service in the next steps.

**Point the identity key path to the data directory:**

```toml
# In miner.toml
identity_key_path = "data/identity.key"
```

---

## 7. Back Up Your Identity Key

```
⚠  THIS IS THE MOST IMPORTANT STEP.

Your identity key is your permanent on-chain node identity.
Every token reward you earn is tied to this key.
If you lose it you lose access to all unclaimed balances.
```

```bash
# View your node ID (public key — safe to share)
cat data/identity.key | xxd -l 32 | head

# Copy the key to a safe location
cp data/identity.key ~/Documents/depin-identity-backup.key
# or copy to a USB drive, encrypted password manager, etc.
```

**Best practices:**
- Store a copy on a USB drive kept offline.
- Store an encrypted copy in your password manager (1Password, Bitwarden).
- Never share `identity.key` with anyone — it is your private key.
- Your **node ID** (the public key hex shown in logs) is safe to share for support requests.

---

## 8. Run as a Background Service

### Linux — systemd

This is the recommended method for Linux. The service starts automatically on
boot and restarts itself if it crashes.

```bash
# Create a dedicated system user (no login shell, no home directory)
sudo useradd --system --no-create-home --shell /usr/sbin/nologin depin-miner

# Move files to a system location
sudo mkdir -p /opt/depin-miner/data
sudo cp ~/depin-miner/depin-miner /opt/depin-miner/
sudo cp ~/depin-miner/miner.toml  /opt/depin-miner/

# Move your identity key if already generated
sudo cp ~/depin-miner/data/identity.key /opt/depin-miner/data/

# Set ownership so only the service user can read the key
sudo chown -R depin-miner:depin-miner /opt/depin-miner
sudo chmod 700 /opt/depin-miner/data
sudo chmod 600 /opt/depin-miner/data/identity.key

# Update miner.toml to use the absolute path
sudo sed -i 's|identity_key_path.*|identity_key_path = "/opt/depin-miner/data/identity.key"|' \
  /opt/depin-miner/miner.toml
```

Create the systemd unit file:

```bash
sudo tee /etc/systemd/system/depin-miner.service > /dev/null << 'SERVICE'
[Unit]
Description=DePIN Uptime Monitor Miner
Documentation=https://github.com/yourorg/depin-miner
After=network-online.target
Wants=network-online.target

[Service]
Type=simple
User=depin-miner
Group=depin-miner
WorkingDirectory=/opt/depin-miner

# Binary and config
ExecStart=/opt/depin-miner/depin-miner
ExecReload=/bin/kill -HUP $MAINPID

# Restart policy
Restart=on-failure
RestartSec=10s
StartLimitInterval=60s
StartLimitBurst=5

# Environment overrides (edit as needed)
Environment=MINER__NETWORK__GATEWAY_ADDR=https://gateway.yourorg.io:443
Environment=MINER__REGION=US
Environment=MINER__LOGGING__JSON=true

# Resource limits
LimitNOFILE=65535
LimitNPROC=4096

# Security hardening
NoNewPrivileges=true
PrivateTmp=true
PrivateDevices=true
ProtectSystem=strict
ProtectHome=true
ReadWritePaths=/opt/depin-miner/data

[Install]
WantedBy=multi-user.target
SERVICE
```

Enable and start the service:

```bash
sudo systemctl daemon-reload
sudo systemctl enable depin-miner
sudo systemctl start depin-miner

# Check status
sudo systemctl status depin-miner

# Follow live logs
sudo journalctl -u depin-miner -f

# View last 100 log lines
sudo journalctl -u depin-miner -n 100 --no-pager
```

**Useful service commands:**

```bash
sudo systemctl stop    depin-miner   # graceful stop
sudo systemctl restart depin-miner   # restart
sudo systemctl disable depin-miner   # stop auto-start on boot
```

---

### macOS — launchd

```bash
# Move files to Applications folder
sudo mkdir -p /usr/local/opt/depin-miner/data
sudo cp ~/depin-miner/depin-miner /usr/local/opt/depin-miner/
sudo cp ~/depin-miner/miner.toml  /usr/local/opt/depin-miner/
sudo cp ~/depin-miner/data/identity.key /usr/local/opt/depin-miner/data/
chmod 600 /usr/local/opt/depin-miner/data/identity.key
```

Create the launchd plist:

```bash
cat > ~/Library/LaunchAgents/io.yourorg.depin-miner.plist << 'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN"
  "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key>
  <string>io.yourorg.depin-miner</string>

  <key>ProgramArguments</key>
  <array>
    <string>/usr/local/opt/depin-miner/depin-miner</string>
  </array>

  <key>WorkingDirectory</key>
  <string>/usr/local/opt/depin-miner</string>

  <key>EnvironmentVariables</key>
  <dict>
    <key>MINER__NETWORK__GATEWAY_ADDR</key>
    <string>https://gateway.yourorg.io:443</string>
    <key>MINER__REGION</key>
    <string>US</string>
    <key>MINER__IDENTITY_KEY_PATH</key>
    <string>/usr/local/opt/depin-miner/data/identity.key</string>
  </dict>

  <key>RunAtLoad</key>
  <true/>
  <key>KeepAlive</key>
  <true/>

  <key>StandardOutPath</key>
  <string>/usr/local/var/log/depin-miner.log</string>
  <key>StandardErrorPath</key>
  <string>/usr/local/var/log/depin-miner.log</string>
</dict>
</plist>
PLIST

# Load the service
launchctl load ~/Library/LaunchAgents/io.yourorg.depin-miner.plist

# Check it is running
launchctl list | grep depin-miner

# Follow logs
tail -f /usr/local/var/log/depin-miner.log

# Stop / start
launchctl unload ~/Library/LaunchAgents/io.yourorg.depin-miner.plist
launchctl load   ~/Library/LaunchAgents/io.yourorg.depin-miner.plist
```

---

### Windows — NSSM Service

[NSSM](https://nssm.cc) (Non-Sucking Service Manager) wraps any executable as a
Windows service with automatic restart on failure.

```powershell
# 1. Download NSSM
Invoke-WebRequest -Uri "https://nssm.cc/release/nssm-2.24.zip" -OutFile nssm.zip
Expand-Archive nssm.zip -DestinationPath C:\nssm
# Add C:\nssm\win64 to your PATH

# 2. Create miner directory
New-Item -ItemType Directory -Path C:\depin-miner\data -Force
Copy-Item depin-miner.exe C:\depin-miner\
Copy-Item miner.toml      C:\depin-miner\

# 3. Install as a service (opens interactive UI)
nssm install DePINMiner C:\depin-miner\depin-miner.exe

# Or install non-interactively:
nssm install DePINMiner C:\depin-miner\depin-miner.exe
nssm set DePINMiner AppDirectory C:\depin-miner
nssm set DePINMiner AppEnvironmentExtra `
  MINER__NETWORK__GATEWAY_ADDR=https://gateway.yourorg.io:443 `
  MINER__REGION=US `
  MINER__IDENTITY_KEY_PATH=C:\depin-miner\data\identity.key
nssm set DePINMiner Start SERVICE_AUTO_START
nssm set DePINMiner AppStdout C:\depin-miner\logs\miner.log
nssm set DePINMiner AppStderr C:\depin-miner\logs\miner.log

# 4. Start the service
nssm start DePINMiner

# 5. Check status
nssm status DePINMiner
```

---

## 9. Docker Installation

Docker is the easiest production deployment method — no binary download
or service setup required.

```bash
# Pull the official image
docker pull ghcr.io/yourorg/depin-miner:latest

# Create a persistent data directory
mkdir -p /opt/depin-miner-data

# Run the container
docker run -d \
  --name depin-miner \
  --restart unless-stopped \
  -v /opt/depin-miner-data:/app/data \
  -e MINER__IDENTITY_KEY_PATH="/app/data/identity.key" \
  -e MINER__NETWORK__GATEWAY_ADDR="https://gateway.yourorg.io:443" \
  -e MINER__REGION="US" \
  -e MINER__LOGGING__JSON="true" \
  ghcr.io/yourorg/depin-miner:latest

# Follow logs
docker logs -f depin-miner

# Stop / start
docker stop  depin-miner
docker start depin-miner
```

**With docker-compose (recommended for easy upgrades):**

```bash
mkdir -p ~/depin-miner && cd ~/depin-miner

cat > docker-compose.yml << 'COMPOSE'
version: "3.9"

services:
  miner:
    image: ghcr.io/yourorg/depin-miner:latest
    container_name: depin-miner
    restart: unless-stopped
    volumes:
      - ./data:/app/data
    environment:
      MINER__IDENTITY_KEY_PATH:              /app/data/identity.key
      MINER__NETWORK__GATEWAY_ADDR:          https://gateway.yourorg.io:443
      MINER__NETWORK__TLS_ENABLED:           "true"
      MINER__NETWORK__HEARTBEAT_INTERVAL_SECS: "15"
      MINER__REGION:                         US
      MINER__SCHEDULER__MAX_CONCURRENCY:     "8"
      MINER__LOGGING__JSON:                  "true"
      MINER__LOGGING__FILTER:                depin_miner=info,warn
    logging:
      driver: "json-file"
      options:
        max-size: "10m"
        max-file: "3"
COMPOSE

# Start
docker compose up -d

# Logs
docker compose logs -f

# Update to latest image
docker compose pull && docker compose up -d
```

> ⚠️ Always mount `./data` as a volume before first run.
> The identity key written there must survive container restarts.

---

## 10. Verify the Miner is Working

**Check the logs for these healthy indicators:**

```
✓ INFO  Stream established; entering receive loop
✓ INFO  Received JobBatch batch_id=... job_count=8
✓ DEBUG Phase 1 – DNS resolved
✓ DEBUG Phase 4 – TTFB measured status=200
```

**Confirm the node is registered on the dashboard:**

1. Go to [https://app.yourorg.io/nodes](https://app.yourorg.io/nodes)
2. Log in with your wallet.
3. Find your node by its **node_id** (the hex string in your logs).
4. You should see status: **Online** and a rising **Probes Submitted** counter.

**Quick health check command:**

```bash
# Linux systemd
sudo systemctl status depin-miner

# Docker
docker inspect --format='{{.State.Status}}' depin-miner
# Expected: running

# Check last 10 log lines
sudo journalctl -u depin-miner -n 10 --no-pager
```

---

## 11. Connect Your Solana Wallet

1. Visit [https://app.yourorg.io](https://app.yourorg.io)
2. Click **Connect Wallet** in the top-right corner.
3. Select your wallet (Phantom, Solflare, Backpack, etc.).
4. Approve the connection request in your wallet.
5. Navigate to **My Node** → you should see your node's statistics.
6. Navigate to **Rewards** → your claimable balance appears here once
   the off-chain ledger syncs to the 10-token threshold.
7. Click **Claim Rewards** and approve the transaction in your wallet.

> **Why does my balance show 0?**
> The off-chain ledger accumulates micro-rewards every second.
> On-chain syncing happens automatically when you reach 10 tokens.
> New nodes typically reach their first sync within 24–72 hours
> depending on network demand.

---

## 12. Firewall & Port Reference

The miner only makes **outbound** connections.
You do not need to open any inbound ports on your router or firewall.

| Connection | Direction | Port | Protocol | Purpose |
|------------|-----------|------|----------|---------|
| To gateway | Outbound | 443 | TCP (TLS) | gRPC job stream |
| To probe targets | Outbound | 443 | TCP (TLS) | HTTPS probes |
| To probe targets | Outbound | 80 | TCP | HTTP probes |
| DNS resolver | Outbound | 53 | UDP/TCP | Name resolution |

If you are behind a strict corporate firewall that blocks outbound port 443
to arbitrary hosts, the miner cannot function. Contact your network
administrator or run it on a home network.

---

## 13. Updating the Miner

### Binary update (systemd)

```bash
# Stop the service
sudo systemctl stop depin-miner

# Download the new binary
curl -Lo /tmp/depin-miner-new \
  https://github.com/yourorg/depin-miner/releases/latest/download/depin-miner-linux-x86_64

# Verify checksum
curl -sL https://github.com/yourorg/depin-miner/releases/latest/download/checksums.txt \
  | sha256sum --check --ignore-missing

# Replace the binary (identity.key is NOT affected — it lives in data/)
sudo mv /tmp/depin-miner-new /opt/depin-miner/depin-miner
sudo chmod +x /opt/depin-miner/depin-miner
sudo chown depin-miner:depin-miner /opt/depin-miner/depin-miner

# Start the service
sudo systemctl start depin-miner

# Verify the new version
sudo journalctl -u depin-miner -n 5 --no-pager | grep version
```

### Docker update

```bash
docker compose pull
docker compose up -d

# Confirm the new version is running
docker logs depin-miner 2>&1 | grep version | head -1
```

> Your `identity.key` and `miner.toml` are never touched during updates.
> Only the binary changes.

---

## 14. Uninstalling

```bash
# Stop and disable the service
sudo systemctl stop    depin-miner
sudo systemctl disable depin-miner
sudo rm /etc/systemd/system/depin-miner.service
sudo systemctl daemon-reload

# Remove files
sudo rm -rf /opt/depin-miner

# Remove the system user
sudo userdel depin-miner
```

> ⚠️ **Claim your rewards before uninstalling.**
> Copy `identity.key` somewhere safe if you plan to re-install later.

---

## 15. Troubleshooting

### "gateway TLS handshake failed"
```
Cause:  TLS certificate issue or wrong gateway URL scheme.
Fix:    Confirm gateway_addr starts with https:// and tls_enabled = true.
        Try: curl -v https://gateway.yourorg.io:443
```

### "DNS resolution failed"
```
Cause:  System DNS resolver cannot resolve target hostnames.
Fix:    Test with: nslookup example.com
        Check /etc/resolv.conf has valid nameservers.
        Try switching to 8.8.8.8 or 1.1.1.1.
```

### "TCP connection timed out" (for probe targets)
```
Cause:  Normal — the target website is unreachable or firewalled.
        This is exactly the data the network is collecting.
        If it affects your gateway connection, see below.
Fix:    Verify outbound port 443 is not blocked by your firewall.
        Test: curl -v telnet://gateway.yourorg.io:443
```

### "Stream established" but no jobs received
```
Cause:  Node not yet approved, wrong region, or gateway queue empty.
Fix:    Check app.yourorg.io/nodes for your node status.
        Confirm your region setting matches available job regions.
        Wait up to 5 minutes — the coordinator may be rebalancing.
```

### High CPU or RAM usage
```
Cause:  max_concurrency set too high for available hardware.
Fix:    Reduce [scheduler] max_concurrency in miner.toml.
        Raspberry Pi:  4
        4 GB machine:  8
        Restart the service after changing.
```

### Service keeps restarting (systemd)
```
Cause:  Configuration error, missing identity key, or gateway unreachable.
Fix:    sudo journalctl -u depin-miner -n 50 --no-pager
        Look for ERROR or panic lines above the restart.
```

### "identity key file must contain exactly 32 bytes"
```
Cause:  identity.key is corrupted or was copied incorrectly.
Fix:    Stop the service.
        Restore from your backup copy.
        If no backup exists, delete identity.key and let the daemon
        generate a new one (you will lose unclaimed balance on the old key).
```

### Check your node ID
```bash
# Your node ID is the hex-encoded Ed25519 public key.
# It appears in the startup log. You can also derive it with:
xxd -l 32 -c 32 /opt/depin-miner/data/identity.key | awk '{print $2}' | tr -d '\n'
```

---

> **Need help?** Open a ticket at [support.yourorg.io](https://support.yourorg.io)
> or join the community Discord at [discord.gg/yourorg](https://discord.gg/yourorg).
> Include your **node_id** and the relevant log lines in your request.
