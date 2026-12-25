//! Private native entry points. The public API is defined in grafton_visca.

mod asynchronous;
mod blocking;
mod connection;
mod drive;
mod error;
mod methods;
mod motion;
mod profiles;

use pyo3::prelude::*;
pyo3::create_exception!(
    grafton_visca,
    ConcurrentWaitError,
    pyo3::exceptions::PyRuntimeError,
    "An operation already has a waiter. Finish that wait or issue a separate STOP."
);

#[pymodule]
fn _native(module: &Bound<'_, PyModule>) -> PyResult<()> {
    module.add("RUST_VERSION", env!("VISCA_CRATE_VERSION"))?;
    module.add("RUST_REVISION", env!("VISCA_REVISION"))?;
    module.add("RUST_COMPILER", env!("VISCA_RUSTC"))?;
    module.add("NativeError", module.py().get_type::<error::NativeError>())?;
    module.add_function(wrap_pyfunction!(profiles::registry, module)?)?;
    module.add_class::<drive::DriveTransfer>()?;
    asynchronous::configure_runtime();
    module.add_function(wrap_pyfunction!(asynchronous::connect_async, module)?)?;
    module.add_class::<asynchronous::AsyncSession>()?;
    module.add_class::<asynchronous::Withdrawal>()?;
    module.add_class::<asynchronous::AsyncCamera>()?;
    module.add_class::<asynchronous::AsyncApplied>()?;
    module.add_class::<asynchronous::AsyncTargetedReceipt>()?;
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
