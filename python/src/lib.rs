//! Private native entry points. The public API is defined in grafton_visca.

mod blocking;
mod connection;
mod error;
mod methods;
mod motion;
mod profiles;

use pyo3::prelude::*;
pyo3::create_exception!(
    _native,
    ConcurrentWaitError,
    pyo3::exceptions::PyRuntimeError
);

#[pymodule]
fn _native(module: &Bound<'_, PyModule>) -> PyResult<()> {
    module.add("RUST_VERSION", env!("VISCA_CRATE_VERSION"))?;
    module.add("RUST_REVISION", env!("VISCA_REVISION"))?;
    module.add("RUST_COMPILER", env!("VISCA_RUSTC"))?;
    module.add("NativeError", module.py().get_type::<error::NativeError>())?;
    module.add_function(wrap_pyfunction!(profiles::registry, module)?)?;
    module.add_class::<blocking::Session>()?;
    module.add_class::<blocking::Camera>()?;
    module.add_class::<blocking::Applied>()?;
    module.add_class::<blocking::TargetedReceipt>()?;
    module.add(
        "ConcurrentWaitError",
        module.py().get_type::<ConcurrentWaitError>(),
    )?;
    Ok(())
}
