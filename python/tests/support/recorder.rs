//! A loopback camera and monotonic wire recorder independent of the GIL.
//! Only one client is accepted. EOF ends the process and its simulator.

use grafton_visca::{
    testing::{CommandType, SimulatorConfig, ViscaCameraSimulator},
    transport::AsyncTransport,
};
use std::{
    error::Error,
    io::{self, Write},
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    net::TcpListener,
};

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn Error>> {
    let listener = TcpListener::bind(("127.0.0.1", 0)).await?;
    println!("{}", listener.local_addr()?);
    let (connection, _) = listener.accept().await?;
    connection.set_nodelay(true)?;
    let (incoming, mut outgoing) = connection.into_split();
    let mut reader = BufReader::new(incoming);
    let mut simulator = ViscaCameraSimulator::new(
        SimulatorConfig::default()
            .with_command_execution_time(CommandType::Zoom, Duration::from_millis(15)),
    );
    let mut response = [0; 1024];
    let mut command = Vec::new();
    let origin = Instant::now();
    loop {
        tokio::select! {
            // Subscribe before the first request can generate a reply.
            biased;
            frame = simulator.recv_into(&mut response) => {
                outgoing.write_all(&response[..frame?.copied_len()]).await?;
            }
            read = reader.read_until(0xff, &mut command) => {
                if read? == 0 {
                    return Ok(());
                }
                let at = origin.elapsed().as_micros();
                {
                    let mut log = io::stdout().lock();
                    write!(log, "{at}")?;
                    for byte in &command {
                        write!(log, " {byte:02x}")?;
                    }
                    writeln!(log)?;
                    log.flush()?;
                }
                simulator.send(&command).await?;
                command.clear();
            }
        }
    }
}
