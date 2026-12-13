use std::{future::Future, marker::PhantomData};

use grafton_visca::{
    config::SessionConfig,
    profiles::{CompileTimeProfile, GenericVisca, ProfileSpec, SonyBrc300},
    r#async::{Camera, CameraSession, Session},
    runtime::TokioRuntime,
    types::PictureEffectMode,
    Error,
};

fn typed_camera_surface<P: CompileTimeProfile>() -> PhantomData<Camera<P>> {
    PhantomData
}

/// A downstream adapter can move the Tokio constructor future across a task
/// boundary before erasing the typed camera behind an object-safe facade.
fn assert_tokio_connector_future<F>(_future: F)
where
    F: Future<Output = Result<CameraSession<GenericVisca>, Error>> + Send + 'static,
{
}

fn assert_tokio_serial_connector_future<F>(_future: F)
where
    F: Future<Output = Result<CameraSession<SonyBrc300>, Error>> + Send + 'static,
{
}

fn tokio_connector_surface(runtime: TokioRuntime) {
    // An async constructor is lazy: this creates (but never polls) the
    // opaque future, so the compile contract cannot perform network I/O.
    assert_tokio_connector_future(
        grafton_visca::r#async::CameraSession::<GenericVisca>::connect_tcp(
            "127.0.0.1:5678",
            runtime.clone(),
        ),
    );
    assert_tokio_connector_future(
        grafton_visca::r#async::CameraSession::<GenericVisca>::connect_udp(
            "127.0.0.1:52381",
            runtime,
        ),
    );
}

fn tokio_serial_connector_surface(runtime: TokioRuntime) {
    // As above, this validates the serial constructor's future type only; no
    // device is opened unless a caller later polls the returned future.
    assert_tokio_serial_connector_future(
        grafton_visca::r#async::CameraSession::<SonyBrc300>::connect_serial(
            "/dev/ttyUSB0",
            9_600,
            runtime,
        ),
    );
}

/// The BRC-300 typed image noun supplies the base view for downstream
/// profile-specific adapters.
fn sony_brc300_image_surface(camera: &Camera<SonyBrc300>) {
    let _ = camera.image();
    let exposure = camera.exposure();
    let _ = exposure.backlight_compensation();
    let _ = exposure.set_backlight_compensation(true);
}

fn main() {
    let profile = ProfileSpec::from_compile_time::<GenericVisca>()
        .expect("the built-in profile must lower to a runtime specification");
    let _json = serde_json::to_string(&profile).expect("profile serialization");
    let _schema = schemars::schema_for!(ProfileSpec);
    let _typescript_name =
        <grafton_visca::types::PanSpeed as ts_rs::TS>::name(&ts_rs::Config::default());

    let _session_config = SessionConfig::from_compile_time::<GenericVisca>()
        .expect("the built-in profile must be accepted by SessionConfig");
    let _: PhantomData<Session> = PhantomData;
    let _: PhantomData<Camera<GenericVisca>> = typed_camera_surface();
    let _ = tokio_connector_surface as fn(TokioRuntime);
    let _ = tokio_serial_connector_surface as fn(TokioRuntime);
    let _ = sony_brc300_image_surface as fn(&Camera<SonyBrc300>);
    let _ = PictureEffectMode::BlackAndWhite;
}

#[cfg(test)]
mod tests {
    use super::*;
    use grafton_visca::wire::WireValue;

    #[tokio::test]
    async fn mount_an_offline_camera_without_opening_it() {
        use grafton_visca::{
            config::TransportOptions,
            mcp::{Access, ViscaServer},
            types::IndividualCameraId,
        };
        use rmcp::{handler::server::router::Router, ServerHandler};

        struct Host;
        impl ServerHandler for Host {}

        let config = SessionConfig::from_compile_time::<GenericVisca>()
            .unwrap()
            .with_transport(TransportOptions::tcp("192.0.2.10"));
        let server = ViscaServer::builder()
            .connection(config, [("lectern", IndividualCameraId::CAMERA_1)])
            .build()
            .unwrap();
        let mounted = server.mount_router(Router::new(Host));
        assert!(mounted.get_info().capabilities.tools.is_some());
        assert!(mounted.get_info().capabilities.resources.is_some());
        assert_eq!(
            serde_json::to_value(Access::default()).unwrap(),
            "read_only"
        );
        let _ = server.tool_router::<Host>();
        let _ = server.prompt_router::<Host>();
        server.shutdown().await.unwrap();
    }

    #[test]
    fn sony_brc300_declares_the_base_image_surface() {
        let profile = ProfileSpec::from_compile_time::<SonyBrc300>()
            .expect("Sony BRC-300 must lower to a runtime profile");
        assert!(profile.capabilities().image.is_some());
    }

    #[test]
    fn picture_effect_contract_keeps_only_source_backed_values() {
        assert_eq!(PictureEffectMode::Off.to_wire(), 0x00);
        assert_eq!(PictureEffectMode::BlackAndWhite.to_wire(), 0x04);
        assert!(matches!(
            PictureEffectMode::from_wire(0x7f),
            Ok(PictureEffectMode::Unknown(value)) if value.value() == 0x7f
        ));
    }
}
