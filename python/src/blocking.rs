use grafton_visca::{blocking, profiles::AnyProfile, types::IndividualCameraId, wire::WireValue};
use pyo3::prelude::*;

use crate::{
    connection::{config, Target},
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

#[pymethods]
impl Camera {
    fn power_status(&self, py: Python<'_>) -> PyResult<u8> {
        py.detach(|| self.0.power().status().map(|status| status.to_wire()))
            .map_err(native)
    }

    fn pan_tilt_position(&self, py: Python<'_>) -> PyResult<(f32, f32)> {
        py.detach(|| {
            self.0
                .pan_tilt()
                .position()
                .map(|position| (position.pan.value(), position.tilt.value()))
        })
        .map_err(native)
    }

    fn zoom_position(&self, py: Python<'_>) -> PyResult<u16> {
        py.detach(|| self.0.zoom().position().map(|position| position.value()))
            .map_err(native)
    }

    fn focus_position(&self, py: Python<'_>) -> PyResult<u16> {
        py.detach(|| self.0.focus().position().map(|position| position.value()))
            .map_err(native)
    }
}
