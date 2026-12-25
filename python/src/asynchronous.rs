//! A single, lazily initialized Tokio runtime. The bridge captures the running
//! Python loop per invocation, never in the runtime or in a global session.

use grafton_visca::{
    operation::{AppliedOnly, Kind, Targeted},
    profiles::AnyProfile,
    r#async as asynchronous,
    request::DriveCommand,
    runtime::TokioRuntime,
    types::IndividualCameraId,
    Result,
};
use pyo3::prelude::*;
use pyo3_async_runtimes::tokio::future_into_py;
use std::{
    future::Future,
    sync::{Arc, Once},
};
use tokio::sync::{Mutex, OwnedMutexGuard};

use crate::{
    connection::{config, Target},
    drive::DriveTransfer,
    error::native,
};

pub fn configure_runtime() {
    static CONFIGURE: Once = Once::new();
    CONFIGURE.call_once(|| {
        let mut builder = tokio::runtime::Builder::new_multi_thread();
        builder
            .worker_threads(2)
            .max_blocking_threads(4)
            .thread_name("visca-async")
            .enable_all();
        pyo3_async_runtimes::tokio::init(builder);
    });
}

#[pyclass(frozen, module = "grafton_visca._native")]
pub struct AsyncSession(asynchronous::Session);

#[pyfunction]
#[pyo3(signature = (transport, endpoint, baud_rate, targets, capacity))]
pub fn connect_async(
    py: Python<'_>,
    transport: String,
    endpoint: String,
    baud_rate: u32,
    targets: Vec<Target>,
    capacity: Option<usize>,
) -> PyResult<Bound<'_, PyAny>> {
    future_into_py(py, async move {
        let config = config(&transport, endpoint, baud_rate, targets, capacity).map_err(native)?;
        let runtime = TokioRuntime::from_current().map_err(native)?;
        asynchronous::Session::connect(&config, runtime)
            .await
            .map(AsyncSession)
            .map_err(native)
    })
}

#[pymethods]
impl AsyncSession {
    fn claim_drive_reports(&self) -> DriveTransfer {
        DriveTransfer(self.0.claim_drive_reports())
    }

    fn camera(&self, address: u8) -> PyResult<AsyncCamera> {
        let address = IndividualCameraId::new(address).map_err(native)?;
        self.0
            .camera::<AnyProfile>(address)
            .map(AsyncCamera)
            .map_err(native)
    }

    fn close<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        let session = self.0.clone();
        future_into_py(py, async move { session.close().await.map_err(native) })
    }
}

#[pyclass(frozen, module = "grafton_visca._native")]
pub struct AsyncCamera(asynchronous::Camera<AnyProfile>);

impl AsyncCamera {
    fn run<'py, T, F>(
        &self,
        py: Python<'py>,
        call: impl FnOnce(asynchronous::Camera<AnyProfile>) -> F,
    ) -> PyResult<Bound<'py, PyAny>>
    where
        T: for<'p> IntoPyObject<'p> + Send + 'static,
        F: Future<Output = Result<T>> + Send + 'static,
    {
        let operation = call(self.0.clone());
        future_into_py(py, async move { operation.await.map_err(native) })
    }
}

struct Receipt<K: Kind> {
    id: String,
    operation: Arc<Mutex<asynchronous::Operation<K>>>,
}

impl<K: Kind> Receipt<K> {
    fn observe<'py, T, F>(
        &self,
        py: Python<'py>,
        wait: impl FnOnce(OwnedMutexGuard<asynchronous::Operation<K>>) -> F + Send + 'static,
    ) -> PyResult<Bound<'py, PyAny>>
    where
        T: for<'p> IntoPyObject<'p> + Send + 'static,
        F: Future<Output = Result<T>> + Send + 'static,
    {
        // A cancelled bridge future can still be dropping its wait when Python
        // starts the next one. Keep the operation in place across that handoff.
        let operation = Arc::clone(&self.operation);
        future_into_py(py, async move {
            wait(operation.lock_owned().await).await.map_err(native)
        })
    }
}

crate::methods::receipt!(AsyncApplied, AppliedOnly, asynchronous, |op| Arc::new(
    Mutex::new(op)
));
crate::methods::receipt!(AsyncTargetedReceipt, Targeted, asynchronous, |op| Arc::new(
    Mutex::new(op)
));

crate::methods::camera_methods!(AsyncCamera, AsyncApplied, AsyncTargetedReceipt, [async move], [.await]);
crate::methods::receipts!(AsyncApplied, AsyncTargetedReceipt, [async move], [.await]);

/// Wake the Rust waiter directly on task cancellation. The shielded Python
/// future acknowledges withdrawal or returns a report if delivery won the race.
#[pyclass(module = "grafton_visca._native")]
pub struct Withdrawal(Option<tokio::sync::oneshot::Sender<()>>);

#[pymethods]
impl Withdrawal {
    fn abandon(&mut self) {
        if let Some(sender) = self.0.take() {
            let _ = sender.send(());
        }
    }
}

impl crate::drive::Driver for AsyncCamera {
    fn drive<'py, D: DriveCommand<AnyProfile> + Send + Sync + 'static>(
        &self,
        py: Python<'py>,
        command: D,
        duration: std::time::Duration,
    ) -> PyResult<Bound<'py, PyAny>> {
        let (abandon, abandoned) = tokio::sync::oneshot::channel();
        let camera = self.0.clone();
        let pending = future_into_py(py, async move {
            // Check withdrawal before submission. A completed transfer still
            // owns its slot until the event loop acknowledges the report.
            tokio::select! {
                biased;
                _ = abandoned => Ok(None),
                result = async { camera.start_drive_for(&command, duration)?.wait(None).await } => {
                    result.map(|delivery| delivery.map(|d| DriveTransfer(vec![d]))).map_err(native)
                }
            }
        })?;
        Ok((Withdrawal(Some(abandon)), pending)
            .into_pyobject(py)?
            .into_any())
    }
}
