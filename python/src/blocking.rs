use grafton_visca::{
    blocking,
    operation::{AppliedOnly, Kind, Targeted},
    profiles::AnyProfile,
    request::DriveCommand,
    types::IndividualCameraId,
    Result,
};
use pyo3::{prelude::*, IntoPyObjectExt};
use std::sync::{Mutex, MutexGuard};

use crate::{
    connection::{config, Target},
    drive::DriveTransfer,
    error::native,
};

#[pyclass(frozen, module = "grafton_visca._native")]
pub struct Session(blocking::Session);

#[pymethods]
impl Session {
    #[new]
    #[pyo3(signature = (transport, endpoint, baud_rate, targets, capacity))]
    fn connect(
        py: Python<'_>,
        transport: String,
        endpoint: String,
        baud_rate: u32,
        targets: Vec<Target>,
        capacity: Option<usize>,
    ) -> PyResult<Self> {
        py.detach(move || {
            let config = config(&transport, endpoint, baud_rate, targets, capacity)?;
            blocking::Session::connect(&config).map(Self)
        })
        .map_err(native)
    }

    fn claim_drive_reports(&self) -> DriveTransfer {
        DriveTransfer(self.0.claim_drive_reports())
    }

    fn camera(&self, address: u8) -> PyResult<Camera> {
        let address = IndividualCameraId::new(address).map_err(native)?;
        self.0
            .camera::<AnyProfile>(address)
            .map(Camera)
            .map_err(native)
    }

    fn close(&self, py: Python<'_>) -> PyResult<()> {
        py.detach(|| self.0.clone().close()).map_err(native)
    }
}

#[pyclass(frozen, module = "grafton_visca._native")]
pub struct Camera(blocking::Camera<AnyProfile>);

impl Camera {
    fn run<'py, T: IntoPyObject<'py> + Send>(
        &self,
        py: Python<'py>,
        call: impl FnOnce(blocking::Camera<AnyProfile>) -> Result<T> + Send,
    ) -> PyResult<Bound<'py, PyAny>> {
        py.detach(|| call(self.0.clone()))
            .map_err(native)?
            .into_bound_py_any(py)
    }
}

struct Receipt<K: Kind> {
    id: String,
    operation: Mutex<blocking::Operation<K>>,
}

impl<K: Kind> Receipt<K> {
    fn observe<'py, T: IntoPyObject<'py> + Send>(
        &self,
        py: Python<'py>,
        wait: impl FnOnce(MutexGuard<'_, blocking::Operation<K>>) -> Result<T> + Send,
    ) -> PyResult<Bound<'py, PyAny>> {
        py.detach(|| {
            let receipt = self.operation.try_lock().map_err(|_| {
                crate::ConcurrentWaitError::new_err("This operation already has a waiter")
            })?;
            wait(receipt).map_err(native)
        })?
        .into_bound_py_any(py)
    }
}

crate::methods::receipt!(Applied, AppliedOnly, blocking, Mutex::new);
crate::methods::receipt!(TargetedReceipt, Targeted, blocking, Mutex::new);

crate::methods::camera_methods!(Camera, Applied, TargetedReceipt, [], []);
crate::methods::receipts!(Applied, TargetedReceipt, [], []);

impl crate::drive::Driver for Camera {
    fn drive<'py, D: DriveCommand<AnyProfile> + Send + Sync + 'static>(
        &self,
        py: Python<'py>,
        command: D,
        duration: std::time::Duration,
    ) -> PyResult<Bound<'py, PyAny>> {
        // Slice observation only. An interrupt drops the scoped waiter,
        // asking the owner to withdraw or expedite its one matching STOP.
        const SIGNAL_INTERVAL: std::time::Duration = std::time::Duration::from_millis(25);
        py.check_signals()?;
        let mut pending = self.0.start_drive_for(&command, duration).map_err(native)?;
        loop {
            let result = py.detach(|| pending.wait(Some(SIGNAL_INTERVAL)));
            py.check_signals()?;
            if let Some(delivery) = result.map_err(native)? {
                return DriveTransfer(vec![delivery]).into_bound_py_any(py);
            }
        }
    }
}
