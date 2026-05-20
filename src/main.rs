mod config;
mod error;
mod engine;
mod network;
mod types;

// Declare the generated protobuf modules so they are visible to the rest of the crate
pub mod generated {
    tonic::include_proto!("miner");
}
use tokio::signal;
use tokio::sync::mpsc;
use tracing::{info, error};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    // 1. Initialize structured logging
    tracing_subscriber::fmt::init();

    // 2. Load the AppConfig (Ensure AppConfig is marked `pub` in src/config.rs)
    let config = config::AppConfig::load()?;
    info!("Configuration loaded successfully. Node ID: {}", config.miner.node_id());

    // 3. Initialize communication channels (Gateway -> Scheduler -> Workers -> Main Stream)
    let (batch_tx, batch_rx) = mpsc::channel(100);
    let (result_tx, result_rx) = mpsc::channel(100);

    // 4. Initialize and run the localized job scheduler
    // Pass the worker result_tx to the scheduler so it can forward worker results out
    let mut scheduler = engine::scheduler::Scheduler::new(
        config.miner.concurrency_limit,
        batch_rx,
        result_tx,
    );

    tokio::spawn(async move {
        scheduler.run().await;
    });

    // 5. Initialize the network stream lifecycle manager
    let stream_manager = network::stream::StreamManager::new(
        config.miner.clone(),
        batch_tx,
        result_rx,
    );

    // 6. Run the gRPC stream processing loop in its own task block
    let stream_handle = tokio::spawn(async move {
        if let Err(e) = stream_manager.run().await {
            error!(error = %e, "Stream manager exited with an unrecoverable failure");
        }
    });

    info!("DePIN Miner daemon initialized. Entering event execution loop.");

    // 7. Graceful SIGTERM/SIGINT handler block
    signal::ctrl_c().await?;
    println!("\nSIGINT/SIGTERM received. Cleaning up worker slots and shutting down...");

    // Abort the network stream task explicitly during shutdown
    stream_handle.abort();

    Ok(())
}
