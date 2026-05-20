//! Bounded-concurrency task scheduler.
//!
//! The scheduler sits between the gRPC ingress stream and the worker pool.
//! Its responsibilities are:
//!
//!  1. **Decouple** – receive `JobBatch` messages from the stream task via an
//!     MPSC channel so the stream reader is never blocked by slow workers.
//!
//!  2. **Bound concurrency** – gate every worker spawn through a
//!     [`tokio::sync::Semaphore`] so the node can never exhaust OS file
//!     descriptors or saturate the local CPU by executing unbounded parallel
//!     probes when a high-density batch arrives.
//!
//!  3. **Route results** – feed each completed [`ProbeMetrics`] into the
//!     outbound result sender that the stream layer drains and transmits to
//!     the gateway.
//!
//! ```text
//!  ┌──────────────┐   JobBatch    ┌─────────────────────────────────────┐
//!  │  gRPC stream │ ─────────── ▶ │  Scheduler loop (MPSC receiver)     │
//!  │  task        │               │                                     │
//!  └──────────────┘               │  for each Job in batch:             │
//!                                 │    acquire Semaphore permit         │
//!                                 │    tokio::spawn(worker::probe) ──── │ ──▶ OS thread
//!                                 │    on completion: release permit    │
//!                                 │    send ProbeMetrics → result_tx ── │ ──▶ stream task
//!                                 └─────────────────────────────────────┘
//! ```

use std::sync::Arc;

use tokio::sync::{Semaphore, mpsc};
use tracing::{debug, error, info, instrument, warn};

use crate::{
    config::SchedulerConfig,
    engine::worker::{JobDescriptor, WorkerContext, probe_target},
    error::MinerError,
    types::metrics::ProbeMetrics,
};

// ─── Public API types ─────────────────────────────────────────────────────────

/// A batch of jobs dispatched by the gateway, mirroring the proto `JobBatch`.
#[derive(Debug)]
pub struct IncomingBatch {
    pub batch_id: String,
    pub jobs:     Vec<IncomingJob>,
}

/// A single job within a batch.
#[derive(Debug)]
pub struct IncomingJob {
    pub job_id:     String,
    pub target_url: String,
    pub timeout_ms: u32,
}

/// Handle passed to the gRPC stream layer for submitting incoming job batches.
///
/// Cheaply clone-able – wraps an `mpsc::Sender` internally.
#[derive(Clone, Debug)]
pub struct BatchSubmitter(mpsc::Sender<IncomingBatch>);

impl BatchSubmitter {
    /// Submit a batch received from the gateway.
    ///
    /// Returns `Err(MinerError::ExecutionDropped)` if the scheduler has shut
    /// down and the channel is closed.
    pub async fn submit(&self, batch: IncomingBatch) -> Result<(), MinerError> {
        self.0.send(batch).await.map_err(|_| MinerError::ExecutionDropped)
    }
}

// ─── Scheduler ───────────────────────────────────────────────────────────────

/// Initialise the scheduler and return:
///  - A [`BatchSubmitter`] that the stream layer uses to inject job batches.
///  - An `mpsc::Receiver<ProbeMetrics>` that the stream layer drains to
///    send results back to the gateway.
///
/// Spawns the scheduler loop as a detached Tokio task.  The loop exits cleanly
/// when the `BatchSubmitter` (and all its clones) are dropped, causing the
/// sender side of the batch channel to close.
pub fn start(
    cfg:            &SchedulerConfig,
    worker_ctx:     WorkerContext,
    result_channel_cap: usize,
) -> (BatchSubmitter, mpsc::Receiver<ProbeMetrics>) {
    let (batch_tx, batch_rx)   = mpsc::channel::<IncomingBatch>(cfg.channel_buffer);
    let (result_tx, result_rx) = mpsc::channel::<ProbeMetrics>(result_channel_cap);

    let semaphore = Arc::new(Semaphore::new(cfg.max_concurrency));

    info!(
        max_concurrency = cfg.max_concurrency,
        channel_buffer  = cfg.channel_buffer,
        "Scheduler starting"
    );

    tokio::spawn(scheduler_loop(
        batch_rx,
        result_tx,
        semaphore,
        worker_ctx,
    ));

    (BatchSubmitter(batch_tx), result_rx)
}

// ─── Scheduler loop ───────────────────────────────────────────────────────────

/// Core scheduling loop.  Runs until the batch channel is closed (i.e., all
/// `BatchSubmitter` handles are dropped, which happens during graceful shutdown).
#[instrument(skip_all)]
async fn scheduler_loop(
    mut batch_rx: mpsc::Receiver<IncomingBatch>,
    result_tx:    mpsc::Sender<ProbeMetrics>,
    semaphore:    Arc<Semaphore>,
    worker_ctx:   WorkerContext,
) {
    let mut total_jobs_dispatched: u64 = 0;
    let mut total_batches: u64         = 0;

    while let Some(batch) = batch_rx.recv().await {
        total_batches += 1;
        let n = batch.jobs.len();

        debug!(
            batch_id   = %batch.batch_id,
            job_count  = n,
            batches_so_far = total_batches,
            "Received job batch"
        );

        for job in batch.jobs {
            total_jobs_dispatched += 1;

            let descriptor = JobDescriptor {
                job_id:     job.job_id,
                batch_id:   batch.batch_id.clone(),
                target_url: job.target_url,
                timeout_ms: job.timeout_ms,
            };

            // ── Acquire semaphore permit ───────────────────────────────────
            //
            // `Semaphore::acquire_owned` returns an `OwnedSemaphorePermit`
            // that is automatically released when the worker task completes,
            // whether it succeeds, panics, or is cancelled.
            let permit = match semaphore.clone().acquire_owned().await {
                Ok(p)  => p,
                Err(_) => {
                    // Semaphore has been closed – this only happens during
                    // process shutdown.  Stop dispatching.
                    warn!("Concurrency semaphore closed; stopping batch dispatch");
                    return;
                }
            };

            let ctx        = worker_ctx.clone();
            let result_tx  = result_tx.clone();

            // ── Spawn worker task ──────────────────────────────────────────
            tokio::spawn(async move {
                // The permit is moved into the task; releasing it when the
                // task finishes ensures the semaphore slot is freed even if
                // `probe_target` panics.
                let _permit = permit;

                let metrics = probe_target(descriptor, ctx).await;

                debug!(
                    job_id  = %metrics.job_id,
                    success = metrics.success,
                    total_us = metrics.latency.total.as_micros(),
                    "Worker completed probe"
                );

                // Forward result to the stream sender.  If the channel is
                // full (back-pressure) this await will yield; if it is closed
                // (shutdown) we simply drop the metric.
                if let Err(e) = result_tx.send(metrics).await {
                    warn!("Result channel closed before probe result could be sent: {e}");
                }
            });
        }

        debug!(
            batch_id           = %batch.batch_id,
            jobs_in_batch      = n,
            total_dispatched   = total_jobs_dispatched,
            "Batch fully dispatched"
        );
    }

    // Batch channel closed – wait briefly for in-flight workers to drain
    // before the result_tx is dropped.
    info!(
        total_batches          = total_batches,
        total_jobs_dispatched  = total_jobs_dispatched,
        "Scheduler loop exiting – no more batches"
    );
}

// ─── Graceful drain helper ────────────────────────────────────────────────────

/// Drain remaining permits from the semaphore to confirm all in-flight workers
/// have finished, then return.
///
/// Called by the shutdown handler after the batch channel is closed.
pub async fn drain_semaphore(semaphore: Arc<Semaphore>, max_concurrency: usize) {
    // Acquiring `max_concurrency` permits means every worker has released its
    // permit, i.e., all workers have finished.
    match semaphore.acquire_many(max_concurrency as u32).await {
        Ok(_permits) => {
            info!("All in-flight workers finished – scheduler fully drained");
        }
        Err(_) => {
            error!("Semaphore closed unexpectedly during drain");
        }
    }
}
