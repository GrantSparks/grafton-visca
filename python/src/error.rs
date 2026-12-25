//! Preserve protocol evidence even on paths returning more than one failure.

use grafton_visca::Error;
use pyo3::{create_exception, exceptions::PyException, PyErr};
use serde_json::{json, Value};

create_exception!(_native, NativeError, PyException);

pub fn evidence(error: &Error) -> Value {
    let mut details = json!({
        "message": error.to_string(),
        "kind": error.kind(),
        "context": error.failure_context(),
        "recovery": error.recovery(),
    });
    match error {
        Error::ObservationTimeout { operation, .. } => {
            details["reason"] = json!("observation_timeout");
            details["operation_id"] = json!(operation);
        }
        Error::MotionSuperseded { axes, .. } => {
            details["reason"] = json!("superseded");
            details["axes"] = json!(axes);
        }
        Error::SettlementSuperseded {
            operation, axes, ..
        } => {
            details["reason"] = json!("superseded");
            details["operation_id"] = json!(operation);
            details["axes"] = json!(axes);
        }
        Error::SettlementObservationFailed {
            operation, source, ..
        } => {
            details["reason"] = json!("settlement_failed");
            details["operation_id"] = json!(operation);
            details["cause"] = evidence(source);
        }
        Error::CancellationObservationFailed { source, .. }
        | Error::CommandFailedAfterAck { source, .. }
        | Error::RequestUnconfirmed { source, .. }
        | Error::WithContext { source, .. } => {
            details["cause"] = evidence(source);
        }
        Error::InquiryFailed { source, .. } => {
            // Shutdown interrupts live inquiries through the inquiry wrapper.
            // Preserve both the terminal evidence and the deliberate close.
            if matches!(source.as_ref(), Error::RuntimeShutdown) {
                details["reason"] = json!("closed");
            }
            details["cause"] = evidence(source);
        }
        Error::ConnectionClosed {
            source: Some(source),
            ..
        }
        | Error::TransportError { source, .. }
        | Error::StreamPoisoned { source, .. }
        | Error::TransmissionNotSent { source, .. } => {
            details["cause"] = evidence(source);
        }
        Error::CancellationNotSupported => details["reason"] = json!("cancel_unsupported"),
        Error::CommandCancelled => details["reason"] = json!("cancelled"),
        Error::RuntimeShutdown => details["reason"] = json!("closed"),
        Error::RuntimeQueueFull { capacity, .. } => {
            details["reason"] = json!("queue_full");
            details["capacity"] = json!(capacity);
        }
        _ => {}
    }
    details
}

pub fn native(error: Error) -> PyErr {
    NativeError::new_err(evidence(&error).to_string())
}
