//! A local MCP server. All operator output goes to stderr.
use std::{collections::BTreeMap, env, net::SocketAddr};

use grafton_visca::{
    config::{SessionConfig, TransportOptions},
    mcp::{Access, Confirmation, ViscaServer, ViscaServerBuilder},
    profiles::ProfileId,
    r#async::Session,
    types::IndividualCameraId,
};
use rmcp::ServiceExt;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

const USAGE: &str = r#"grafton-visca-mcp [options] --camera NAME PROFILE tcp|udp HOST[:PORT]
grafton-visca-mcp [options] --camera NAME PROFILE serial DEVICE BAUD ID
grafton-visca-mcp [options] --simulate [--name NAME]...

Repeat --camera to register more targets. Serial IDs are 1 through 7.
The server starts read-only over stdio. It reads no live camera defaults.

  --control              Enable typed writes and STOP
  --confirm MODE         none (default), persistent or all
  --workflow-skill       Expose the camera workflow skill
  --http IP:PORT         Serve /mcp on loopback (requires mcp-http)
  --simulate             Rehearse with the simulator (requires test-utils)
  --name NAME            Name a simulated camera (default lectern)
  --help                 Print usage and built-in profiles
  --version              Print the version"#;

#[derive(Default)]
struct Options {
    server: ViscaServerBuilder,
    http: Option<SocketAddr>,
    simulate: bool,
    names: Vec<String>,
}

struct Bus {
    baud: u32,
    config: SessionConfig,
    names: Vec<(String, IndividualCameraId)>,
}

fn next(args: &mut impl Iterator<Item = String>) -> Result<String> {
    args.next()
        .filter(|s| !s.is_empty() && !s.starts_with("--"))
        .ok_or_else(|| "Missing argument. See --help for usage".into())
}

fn options(mut args: impl Iterator<Item = String>) -> Result<Option<Options>> {
    let mut options = Options::default();
    let mut buses = BTreeMap::<String, Bus>::new();
    let mut live = false;
    while let Some(flag) = args.next() {
        match flag.as_str() {
            "--help" | "-h" => {
                eprintln!(
                    "{USAGE}\n\nProfiles\n  {}",
                    ProfileId::all()
                        .iter()
                        .map(ProfileId::as_str)
                        .collect::<Vec<_>>()
                        .join(", ")
                );
                return Ok(None);
            }
            "--version" | "-V" => {
                eprintln!("grafton-visca-mcp {}", env!("CARGO_PKG_VERSION"));
                return Ok(None);
            }
            "--control" => options.server = options.server.access(Access::Control),
            "--workflow-skill" => options.server = options.server.workflow_skill(true),
            "--confirm" => {
                options.server = options
                    .server
                    .confirmation(match next(&mut args)?.as_str() {
                        "none" => Confirmation::None,
                        "persistent" => Confirmation::Persistent,
                        "all" => Confirmation::All,
                        _ => return Err("Choose --confirm none, persistent or all".into()),
                    })
            }
            "--http" => {
                if !cfg!(feature = "mcp-http") {
                    return Err("--http requires mcp-http".into());
                }
                let addr: SocketAddr = next(&mut args)?.parse()?;
                if !addr.ip().is_loopback() {
                    return Err("--http requires a loopback IP address".into());
                }
                if options.http.replace(addr).is_some() {
                    return Err("Specify --http once".into());
                }
            }
            "--simulate" => options.simulate = true,
            "--name" => options.names.push(next(&mut args)?),
            "--camera" => {
                live = true;
                let name = next(&mut args)?;
                let profile = next(&mut args)?.parse::<ProfileId>()?.spec()?;
                let kind = next(&mut args)?;
                let endpoint = next(&mut args)?;
                match kind.as_str() {
                    "tcp" | "udp" => {
                        let id = profile.capabilities().default_camera_id;
                        let transport = if kind == "tcp" {
                            TransportOptions::tcp(endpoint)
                        } else {
                            TransportOptions::udp(endpoint)
                        };
                        let config = SessionConfig::new(profile).with_transport(transport);
                        options.server = options.server.connection(config, [(name, id)]);
                    }
                    "serial" => {
                        let baud = next(&mut args)?.parse::<u32>()?;
                        let id = IndividualCameraId::try_from(next(&mut args)?.parse::<u8>()?)?;
                        if let Some(bus) = buses.get_mut(&endpoint) {
                            if bus.baud != baud {
                                return Err("Use one baud rate for a shared serial bus".into());
                            }
                            bus.config = bus.config.clone().with_target(id, profile)?;
                            bus.names.push((name, id));
                        } else {
                            let config = SessionConfig::for_target(id, profile)
                                .with_transport(TransportOptions::serial(&endpoint, baud));
                            buses.insert(
                                endpoint,
                                Bus {
                                    baud,
                                    config,
                                    names: vec![(name, id)],
                                },
                            );
                        }
                    }
                    _ => return Err("Choose tcp, udp or serial".into()),
                }
            }
            _ => return Err(format!("Unknown option {flag}. See --help for usage").into()),
        }
    }
    if options.simulate {
        if live {
            return Err("--simulate refuses live --camera targets".into());
        }
        if !cfg!(feature = "test-utils") {
            return Err("--simulate requires the test-utils feature".into());
        }
        if options.names.is_empty() {
            options.names.push("lectern".into());
        }
    } else {
        if !options.names.is_empty() {
            return Err("--name requires --simulate".into());
        }
        if !live {
            return Err("Specify --camera or --simulate. See --help for usage".into());
        }
    }
    for bus in buses.into_values() {
        options.server = options.server.connection(bus.config, bus.names);
    }
    Ok(Some(options))
}

async fn build(options: Options) -> Result<(ViscaServer, Vec<Session>)> {
    #[cfg(feature = "test-utils")]
    if options.simulate {
        use grafton_visca::{runtime::TokioRuntime, testing::ViscaCameraSimulator};
        let mut builder = options.server;
        let mut sessions = Vec::new();
        let config = SessionConfig::new(ProfileId::PtzOpticsG2.spec()?);
        for name in options.names {
            let session = Session::open(
                ViscaCameraSimulator::default(),
                &config,
                TokioRuntime::from_current()?,
            )
            .await?;
            builder = builder.camera(
                name,
                session
                    .camera::<grafton_visca::profiles::PtzOpticsG2>(IndividualCameraId::CAMERA_1)?,
            );
            sessions.push(session);
        }
        return Ok((builder.build()?, sessions));
    }
    Ok((options.server.build()?, Vec::new()))
}

async fn shutdown_signal() {
    #[cfg(unix)]
    if let Ok(mut terminate) =
        tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
    {
        tokio::select! {
            _=tokio::signal::ctrl_c()=>{},
            _=terminate.recv()=>{},
        }
        return;
    }
    let _ = tokio::signal::ctrl_c().await;
}

async fn serve(server: &ViscaServer, http: Option<SocketAddr>) -> Result<()> {
    if let Some(addr) = http {
        #[cfg(feature = "mcp-http")]
        {
            let listener = tokio::net::TcpListener::bind(addr).await?;
            eprintln!("Listening at http://{}/mcp", listener.local_addr()?);
            let (stop, stopped) = tokio::sync::oneshot::channel();
            let serving = server.serve_http(listener, async {
                let _ = stopped.await;
            });
            tokio::pin!(serving);
            tokio::select! {
                result = &mut serving => result?,
                _ = shutdown_signal() => {
                    // Start STOP immediately, while the HTTP server drains
                    // long-running requests and subscription streams.
                    let _ = stop.send(());
                    let (transport, cleanup) = tokio::join!(serving, server.shutdown());
                    cleanup?;
                    transport?;
                }
            }
            return Ok(());
        }
        #[cfg(not(feature = "mcp-http"))]
        return Err(format!("HTTP on {addr} requires mcp-http").into());
    }
    let serving = async {
        let service = server.clone().serve(rmcp::transport::stdio_pipes()).await?;
        service.waiting().await?;
        Ok(())
    };
    tokio::select! {
        _ = shutdown_signal() => Ok(()),
        result = serving => result,
    }
}

#[tokio::main]
async fn main() -> Result<()> {
    let Some(options) = options(env::args().skip(1))? else {
        return Ok(());
    };
    let http = options.http;
    let (server, sessions) = build(options).await?;
    let outcome = serve(&server, http).await;
    let mut cleanup = server.shutdown().await;
    for session in sessions {
        cleanup = cleanup.and(session.close().await);
    }
    cleanup?;
    outcome
}
