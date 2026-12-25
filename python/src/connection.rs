//! Build the full registration table before asking Rust to connect.

use grafton_visca::{
    config::{MountPosition, SessionConfig, TransportOptions},
    profiles::ProfileId,
    types::IndividualCameraId,
    Error, Result,
};
use std::num::NonZeroUsize;

pub type Target = (i64, String, Option<String>);

pub fn config(
    transport: &str,
    endpoint: String,
    baud_rate: u32,
    targets: Vec<Target>,
    capacity: Option<usize>,
) -> Result<SessionConfig> {
    let options = match transport {
        "tcp" => TransportOptions::tcp(endpoint),
        "udp" => TransportOptions::udp(endpoint),
        "serial" => TransportOptions::serial(endpoint, baud_rate),
        _ => {
            return Err(Error::invalid_parameter(
                "transport",
                transport.to_owned(),
                "expected tcp, udp or serial",
            ))
        }
    };
    let mut session: Option<SessionConfig> = None;
    for (address, profile, mount) in targets {
        let address = u8::try_from(address).map_err(|_| {
            Error::invalid_parameter(
                "camera_id",
                address.to_string(),
                "expected an individual camera ID",
            )
        })?;
        let address = IndividualCameraId::new(address)?;
        let profile: ProfileId = profile.parse()?;
        let mut next = match session {
            None => SessionConfig::for_target(address, profile.spec()?),
            Some(config) => config.with_target(address, profile)?,
        };
        if let Some(mount) = mount {
            let mount = match mount.as_str() {
                "desktop" => MountPosition::Desktop,
                "ceiling" => MountPosition::Ceiling,
                _ => {
                    return Err(Error::invalid_parameter(
                        "mount",
                        mount,
                        "expected desktop or ceiling",
                    ))
                }
            };
            next = next.with_mount(address, mount)?;
        }
        session = Some(next);
    }
    let mut config = session.ok_or_else(|| {
        Error::invalid_parameter("targets", "empty", "at least one camera is required")
    })?;
    if let Some(capacity) = capacity {
        config = config.with_admission_capacity(NonZeroUsize::new(capacity).ok_or_else(|| {
            Error::invalid_parameter("admission_capacity", "0", "expected a positive capacity")
        })?);
    }
    Ok(config.with_transport(options))
}
