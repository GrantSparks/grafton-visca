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
    runtime::owner::DriveStop,
    Error, HaltOutcome, Result,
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
        lock(&self.failure).clone().map_or(Ok(()), Err)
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
        let (mut tx, rx) = oneshot::channel();
        let expires = live.owner().deadline_after(duration)?;
        let (claim, admission) = live.owner().begin_drive(prepared, halt, expires)?;
        let generation = live.generation;
        // Keep observing independently of the MCP request. The owner
        // enforces the deadline even if both tasks disappear.
        tokio::spawn(async move {
            let (watch, receipt) = match admission.wait().await {
                Ok(admitted) => admitted,
                Err(error) => {
                    let _ = tx.send(Err(error));
                    return;
                }
            };
            let wait = receipt.wait();
            let stop = watch.observe();
            tokio::pin!(wait, stop);
            let mut applied = None;
            let mut reason = None;
            let stopped = loop {
                tokio::select! {
                    biased;
                    result = &mut wait, if applied.is_none() => {
                        if result.is_err() && reason.is_none() {
                            reason = Some("drive_failed");
                            watch.stop();
                        }
                        applied = Some(result);
                    }
                    result = &mut stop => break result,
                    _ = tx.closed(), if reason.is_none() => {
                        reason = Some("abandoned");
                        watch.stop();
                    }
                    _ = closing.changed(), if reason.is_none() => {
                        reason = Some("shutdown");
                        watch.stop();
                    }
                }
            };
            let reason = match stopped {
                Ok(DriveStop::Superseded(_)) => "superseded",
                Ok(DriveStop::NoEffect(_)) => "not_started",
                _ => reason.unwrap_or("expired"),
            };
            let mut reply = active.0.drive_outcome(generation, stopped, applied);
            reply["stop_reason"] = json!(reason);
            reply["duration_ms"] = json!(duration.as_millis());
            let _ = tx.send(Ok(reply));
        });
        let result = rx
            .await
            .map_err(|_| invalid("Drive supervisor ended. Send STOP and verify motion"))?;
        claim.complete();
        result
    }

    fn drive_outcome(
        &self,
        generation: uuid::Uuid,
        stopped: Result<DriveStop>,
        applied: Option<Result<()>>,
    ) -> Value {
        let record = |error: &Error| {
            self.failed(generation, error);
            *lock(&self.drives.failure) = Some(error.clone());
        };
        let mut reply = match stopped {
            Ok(DriveStop::Halt {
                replacement_unconfirmed,
                report,
            }) => {
                for axis in [&report.pan_tilt, &report.zoom, &report.focus] {
                    if let HaltOutcome::Failed(error) = axis {
                        record(error);
                    }
                }
                let mut value = result::halt(report, true);
                if replacement_unconfirmed {
                    value["replacement_unconfirmed"] = json!(true);
                    value["next_action"] = json!("A later move was unconfirmed when STOP was due. Check motion and current position before continuing.");
                }
                value
            }
            Ok(DriveStop::Superseded(axes)) => {
                let mut value = result::failure(&Error::CommandCancelled);
                value["status"] = json!("superseded");
                value["axes"] = json!(super::discovery::axes(Some(axes)));
                value["error"]["message"] = json!(
                    "A later move or STOP was applied on this axis. The earlier timer was retired."
                );
                value["next_action"] =
                    json!("Check current position and motion. Do not repeat the earlier drive.");
                value
            }
            Ok(DriveStop::NoEffect(error)) => result::failure(&error),
            Err(error) => {
                record(&error);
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
                } else if reply["error"] != failure["error"] {
                    // Preserve the STOP outcome and its recovery advice.
                    reply["drive_error"] = failure["error"].take();
                }
            }
            _ => {}
        }
        reply
    }
}
