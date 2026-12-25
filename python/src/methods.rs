//! The two native facades have the same operation surface. Keep validation
//! and argument order in one place. Each adapter runs its own Rust operations.

macro_rules! camera_methods {
    ($camera:ident, $applied:ident, $targeted:ident, [$($task:tt)*], [$($wait:tt)*]) => {
        #[pymethods]
        impl $camera {
            fn power_status<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
                self.run(py, |camera| $($task)* {
                    use grafton_visca::wire::WireValue;
                    Ok(camera.power().status() $($wait)* ?.to_wire())
                })
            }

            fn pan_tilt_position<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
                self.run(py, |camera| $($task)* {
                    let position = camera.pan_tilt().position() $($wait)* ?;
                    Ok((position.pan.value(), position.tilt.value()))
                })
            }

            fn zoom_position<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
                self.run(py, |camera| $($task)* {
                    Ok(camera.zoom().position() $($wait)* ?.value())
                })
            }

            fn focus_position<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
                self.run(py, |camera| $($task)* {
                    Ok(camera.focus().position() $($wait)* ?.value())
                })
            }

            fn home<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
                self.run(py, |camera| $($task)* {
                    camera.pan_tilt().home() $($wait)* .map($targeted::from)
                })
            }

            fn reset<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
                self.run(py, |camera| $($task)* {
                    camera.pan_tilt().reset() $($wait)* .map($targeted::from)
                })
            }

            fn pan_tilt_move<'py>(
                &self, py: Python<'py>, relative: bool, pan: f64, tilt: f64,
                pan_speed: i64, tilt_speed: i64,
            ) -> PyResult<Bound<'py, PyAny>> {
                self.run(py, move |camera| $($task)* {
                    let position = $crate::motion::position(camera.registration(), relative, pan, tilt)?;
                    let speed = $crate::motion::speed(pan_speed, tilt_speed)?;
                    if relative {
                        camera.pan_tilt().relative(position, speed) $($wait)* .map($targeted::from)
                    } else {
                        camera.pan_tilt().absolute(position, speed) $($wait)* .map($targeted::from)
                    }
                })
            }

            fn set_zoom<'py>(&self, py: Python<'py>, code: i64) -> PyResult<Bound<'py, PyAny>> {
                self.run(py, move |camera| $($task)* {
                    let value = grafton_visca::types::ZoomPosition::new($crate::motion::code(code, "zoom_code")?)?;
                    camera.zoom().set_position(value) $($wait)* .map($targeted::from)
                })
            }

            fn set_focus<'py>(&self, py: Python<'py>, code: i64) -> PyResult<Bound<'py, PyAny>> {
                self.run(py, move |camera| $($task)* {
                    let value = grafton_visca::types::FocusPosition::new($crate::motion::code(code, "focus_code")?)?;
                    camera.focus().set_position(value) $($wait)* .map($targeted::from)
                })
            }

            fn infinity<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
                self.run(py, |camera| $($task)* {
                    camera.focus().infinity() $($wait)* .map($targeted::from)
                })
            }

            fn recall<'py>(&self, py: Python<'py>, number: i64) -> PyResult<Bound<'py, PyAny>> {
                self.run(py, move |camera| $($task)* {
                    let preset = grafton_visca::types::PresetNumber::new($crate::motion::code(number, "preset")?)?;
                    camera.presets().recall(preset) $($wait)* .map($targeted::from)
                })
            }

            fn pan_tilt_stop<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
                self.run(py, |camera| $($task)* {
                    camera.pan_tilt().stop() $($wait)* .map($applied::from)
                })
            }

            fn zoom_stop<'py>(&self, py: Python<'py>, high_resolution: bool) -> PyResult<Bound<'py, PyAny>> {
                self.run(py, move |camera| $($task)* {
                    if high_resolution {
                        camera.zoom().stop_high_resolution() $($wait)* .map($applied::from)
                    } else {
                        camera.zoom().stop() $($wait)* .map($applied::from)
                    }
                })
            }

            fn focus_stop<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
                self.run(py, |camera| $($task)* {
                    camera.focus().stop() $($wait)* .map($applied::from)
                })
            }

            fn push_auto_focus_release<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
                self.run(py, |camera| $($task)* {
                    camera.focus().push_auto_focus_release() $($wait)* .map($applied::from)
                })
            }

            fn pan_tilt_drive<'py>(
                &self, py: Python<'py>, direction: &str, pan_speed: i64, tilt_speed: i64, seconds: f64,
            ) -> PyResult<Bound<'py, PyAny>> {
                $crate::drive::pan_tilt(self, py, direction, pan_speed, tilt_speed, seconds)
            }

            fn zoom_drive<'py>(
                &self, py: Python<'py>, tele: bool, speed: Option<i64>, high_resolution: bool, seconds: f64,
            ) -> PyResult<Bound<'py, PyAny>> {
                $crate::drive::zoom(self, py, tele, speed, high_resolution, seconds)
            }

            fn focus_drive<'py>(
                &self, py: Python<'py>, near: bool, speed: Option<i64>, seconds: f64,
            ) -> PyResult<Bound<'py, PyAny>> {
                $crate::drive::focus(self, py, near, speed, seconds)
            }

            fn push_auto_focus<'py>(&self, py: Python<'py>, seconds: f64) -> PyResult<Bound<'py, PyAny>> {
                $crate::drive::push_auto_focus(self, py, seconds)
            }

            fn stop_all<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
                self.run(py, |camera| $($task)* {
                    let report = camera.motion().stop_all() $($wait)* ?;
                    Ok($crate::motion::halt(&report).to_string())
                })
            }
        }
    };
}
pub(crate) use camera_methods;

macro_rules! receipt {
    ($name:ident, $kind:ty, $mode:ident, $lock:expr) => {
        #[pyclass(frozen, module = "grafton_visca._native")]
        pub struct $name(Receipt<$kind>);

        impl From<$mode::Operation<$kind>> for $name {
            fn from(operation: $mode::Operation<$kind>) -> Self {
                Self(Receipt {
                    id: operation.id().to_string(),
                    operation: ($lock)(operation),
                })
            }
        }
    };
}
pub(crate) use receipt;

macro_rules! receipt_methods {
    ($name:ident, [$($task:tt)*], [$($wait:tt)*], $($extra:tt)*) => {
        #[pymethods]
        impl $name {
            #[getter]
            fn id(&self) -> &str {
                &self.0.id
            }

            fn applied<'py>(&self, py: Python<'py>, timeout: Option<f64>) -> PyResult<Bound<'py, PyAny>> {
                self.0.observe(py, move |mut op| $($task)* {
                    match $crate::motion::timeout(timeout)? {
                        Some(timeout) => op.applied_with_timeout(timeout) $($wait)*,
                        None => op.applied() $($wait)*,
                    }
                })
            }

            fn cancel<'py>(&self, py: Python<'py>, timeout: Option<f64>) -> PyResult<Bound<'py, PyAny>> {
                self.0.observe(py, move |mut op| $($task)* {
                    let outcome = match $crate::motion::timeout(timeout)? {
                        Some(timeout) => op.cancel_with_timeout(timeout) $($wait)* ?,
                        None => op.cancel() $($wait)* ?,
                    };
                    Ok(serde_json::json!(outcome).to_string())
                })
            }

            $($extra)*
        }
    };
}

macro_rules! receipts {
    ($applied:ident, $targeted:ident, [$($task:tt)*], [$($wait:tt)*]) => {
        $crate::methods::receipt_methods!($applied, [$($task)*], [$($wait)*],);
        $crate::methods::receipt_methods!($targeted, [$($task)*], [$($wait)*],
            fn settled<'py>(&self, py: Python<'py>, timeout: Option<f64>) -> PyResult<Bound<'py, PyAny>> {
                self.0.observe(py, move |mut op| $($task)* {
                    let settlement = match $crate::motion::timeout(timeout)? {
                        Some(timeout) => op.settled_with_timeout(timeout) $($wait)* ?,
                        None => op.settled() $($wait)* ?,
                    };
                    Ok(serde_json::json!(settlement).to_string())
                })
            }
        );
    };
}
pub(crate) use {receipt_methods, receipts};
