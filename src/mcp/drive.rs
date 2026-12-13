//! A continuous drive is a bounded call. Its cleanup must outlive the MCP
//! request, including the instant the owner accepts the admission.

use serde_json::{json, Value};
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::sync::{oneshot, watch};

use super::{catalog::invalid, lock, result, session::Live, Target};
use crate::{
    command::semantics::StopCommand,
    completion::AppliedOnly,
    prepared::{self, PreparedOperation},
    Error, HaltOutcome, HaltReport, Result,
};

pub(super) struct Drives {
    active: watch::Sender<usize>,
    failure: Mutex<Option<Error>>,
}

impl Default for Drives {
    fn default() -> Self {
        Self {
            active: watch::channel(0).0,
            failure: Mutex::new(None),
        }
    }
}

impl Drives {
    pub async fn drain(&self) -> Result<()> {
        let mut active = self.active.subscribe();
        let _ = active.wait_for(|count| *count == 0).await;
        lock(&self.failure).take().map_or(Ok(()), Err)
    }
}

struct Active(Arc<Target>);

impl Drop for Active {
    fn drop(&mut self) {
        self.0.drives.active.send_modify(|n| *n -= 1);
    }
}

impl Target {
    pub async fn drive(
        self: &Arc<Self>,
        live: &Live,
        stop: StopCommand,
        duration: Duration,
        prepared: PreparedOperation<AppliedOnly>,
    ) -> Result<Value> {
        let halt = prepared::prepare_drive_halt(
            live.camera.registration(),
            live.owner().validated_tuning(),
            stop,
        )?;
        self.drives.active.send_modify(|n| *n += 1);
        let active = Active(self.clone());
        let mut closing = self.closing.clone();
        if *closing.borrow_and_update() {
            return Err(invalid("Service shutting down"));
        }
        let owner = live.owner().clone();
        let (mut tx, rx) = oneshot::channel();
        let expires = owner.deadline_after(duration)?;
        let (claim, admission) = live.owner().begin_drive(prepared, expires)?;
        let generation = live.generation;
        // No await between enqueue and installing cleanup. Withdrawing the
        // claim rejects an unadmitted drive. After claim, dropping rx instead
        // triggers an immediate conditional halt.
        tokio::spawn(async move {
            let (guard, receipt) = match admission.wait().await {
                Ok(admitted) => admitted,
                Err(error) => {
                    let _ = tx.send(Err(error));
                    return;
                }
            };
            let mut expire = owner.sleep(expires.saturating_duration_since(owner.now()));
            let wait = receipt.wait();
            tokio::pin!(wait);
            let mut applied = None;
            let reason = loop {
                tokio::select! {
                    biased;
                    _ = tx.closed() => break "abandoned",
                    _ = closing.changed() => break "shutdown",
                    _ = &mut expire => break "expired",
                    result = &mut wait, if applied.is_none() => {
                        let failed = result.is_err();
                        applied = Some(result);
                        if failed { break "drive_failed"; }
                    }
                }
            };
            let stopped = owner.halt_guarded(halt, owner.now(), Some(guard)).await;
            let mut reply = active.0.drive_outcome(generation, stopped, applied);
            reply["stop_reason"] = json!(reason);
            reply["duration_ms"] = json!(duration.as_millis());
            let _ = tx.send(Ok(reply));
        });
        let result = rx
            .await
            .map_err(|_| invalid("Drive supervisor ended. Send STOP and verify motion"))?;
        drop(claim);
        result
    }

    fn drive_outcome(
        &self,
        generation: uuid::Uuid,
        stopped: Result<HaltReport>,
        applied: Option<Result<()>>,
    ) -> Value {
        let record = |error: &Error| {
            self.failed(generation, error);
            *lock(&self.drives.failure) = Some(error.clone());
        };
        let mut reply = match stopped {
            Ok(report) => {
                for axis in [&report.pan_tilt, &report.zoom, &report.focus] {
                    if let HaltOutcome::Failed(error) = axis {
                        record(error);
                    }
                }
                result::halt(report, true)
            }
            Err(error) => {
                if !matches!(error, Error::SettlementSuperseded { .. }) {
                    record(&error);
                }
                result::failure(&error)
            }
        };
        reply["admitted"] = json!(true);
        reply["applied"] = json!(matches!(applied, Some(Ok(()))));
        reply["rest"] = json!("unverified");
        match applied {
            None if reply["status"] == "completed" => {
                reply["status"] = json!("unconfirmed");
                reply["next_action"] = json!("STOP was applied. Drive application and rest remain unverified. Check position and motion.");
            }
            Some(Err(error)) => {
                self.failed(generation, &error);
                let mut failure = result::failure(&error);
                if reply["status"] == "completed" {
                    for key in ["status", "error", "next_action"] {
                        reply[key] = failure[key].take();
                    }
                } else {
                    // Preserve the STOP outcome and its recovery advice.
                    reply["drive_error"] = failure["error"].take();
                }
            }
            _ => {}
        }
        reply
    }
}
