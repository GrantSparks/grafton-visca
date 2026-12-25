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
    operation::{DriveApplication, DriveReport, DriveStopReason},
    prepared::{self, PreparedOperation},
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
        let (tx, mut rx) = oneshot::channel();
        let (claim, mut admission) = live.owner().begin_drive(prepared, halt, duration)?;
        let generation = live.generation;
        let owner = live.owner().clone();
        // Keep the service's failure record even if the client disappears.
        // All motion policy and evidence collection live in the session.
        tokio::spawn(async move {
            let result = owner
                .observe_drive(&mut admission, None)
                .await
                .and_then(|delivery| delivery.ok_or(Error::OwnerTerminated)?.receive())
                .map(|report| active.0.drive_outcome(generation, report));
            let _ = tx.send(result);
        });
        let result = tokio::select! {
            answer = &mut rx => answer,
            _ = closing.changed() => {
                claim.shutdown();
                rx.await
            }
        }
        .map_err(|_| invalid("Drive observer ended. Send STOP and verify motion"))?;
        claim.complete();
        result
    }

    fn drive_outcome(&self, generation: uuid::Uuid, drive: DriveReport) -> Value {
        let record = |error: &Error| {
            self.failed(generation, error);
            *lock(&self.drives.failure) = Some(error.clone());
        };
        let mut reply = match drive.halt {
            Some(report) => {
                for axis in [&report.pan_tilt, &report.zoom, &report.focus] {
                    if let HaltOutcome::Failed(error) = axis {
                        record(error);
                    }
                }
                let mut value = result::halt(report);
                if drive.replacement_unconfirmed {
                    value["replacement_unconfirmed"] = json!(true);
                    value["next_action"] = json!("A later move was unconfirmed when STOP was due. Check motion and current position before continuing.");
                }
                value
            }
            None if drive.stop_reason == DriveStopReason::Superseded => {
                let mut value = result::failure(&Error::CommandCancelled);
                value["status"] = json!("superseded");
                value["axes"] = json!(super::discovery::axes(Some(drive.axes)));
                value["error"]["message"] = json!(
                    "A later move or STOP was applied on this axis. The earlier timer was retired."
                );
                value["next_action"] =
                    json!("Check current position and motion. Do not repeat the earlier drive.");
                value
            }
            None => match &drive.application {
                DriveApplication::Failed(error) => result::failure(error),
                _ => result::failure(&Error::CommandCancelled),
            },
        };
        reply["stop_reason"] = json!(drive.stop_reason);
        reply["cleanup"] = json!(drive.cleanup);
        reply["duration_ms"] = json!(drive.duration.as_millis());
        reply["admitted"] = json!(true);
        reply["applied"] = json!(matches!(drive.application, DriveApplication::Applied));
        reply["rest"] = json!("unverified");
        match drive.application {
            DriveApplication::Unconfirmed if reply["status"] == "completed" => {
                reply["status"] = json!("unconfirmed");
                reply["next_action"] = json!("STOP was applied. Drive application and rest remain unverified. Check position and motion.");
            }
            DriveApplication::Failed(error) => {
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
