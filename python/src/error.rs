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
