//! Exercise lazy connections with real loopback sockets, independent of
//! the simulator and the schema/dispatch macros.

use super::*;
use grafton_visca::config::TransportOptions;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream, UdpSocket},
};

pub(super) fn config(listener: &TcpListener) -> SessionConfig {
    SessionConfig::from_compile_time::<PtzOpticsG2>()
        .unwrap()
        .with_transport(TransportOptions::tcp(
            listener.local_addr().unwrap().to_string(),
        ))
}

pub(super) async fn receive(stream: &mut TcpStream, expected: &[u8]) {
    let mut bytes = vec![0; expected.len()];
    timeout(BUDGET, stream.read_exact(&mut bytes))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(bytes, expected);
}

#[tokio::test]
async fn reconnect_retires_approvals_and_operations_without_replaying_a_write() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let server = ViscaServer::builder()
        .connection(config(&listener), [("lectern", CAMERA)])
        .access(Access::Control)
        .confirmation(Confirmation::Persistent)
        .build()
        .unwrap();
    let client = connect(server.clone(), Operator::default(), true).await;
    let other = connect(server.clone(), Operator::default(), true).await;
    let peer = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        receive(&mut stream, SET_ZOOM).await;
        stream
            .write_all(&[0x90, 0x41, 0xff, 0x90, 0x51, 0xff])
            .await
            .unwrap();
        receive(&mut stream, READ_ZOOM).await;
        stream
            .write_all(&[0x90, 0x50, 1, 0, 0, 0, 0xff])
            .await
            .unwrap();
        // Lose the connection after the next write and before its ACK.
        receive(&mut stream, SET_ZOOM).await;
        drop(stream);
        let (mut next, _) = listener.accept().await.unwrap();
        receive(&mut next, READ_ZOOM).await;
        next.write_all(&[0x90, 0x50, 2, 0, 0, 0, 0xff])
            .await
            .unwrap();
        let mut unexpected = vec![];
        next.read_to_end(&mut unexpected).await.unwrap();
        assert!(unexpected.is_empty(), "{unexpected:?}");
    });
    let args = json!({"position":4096});
    let first = call(&client, "visca_set_zoom", args.clone()).await;
    assert_eq!(
        call(&other, "visca_read", read("lectern")).await["value"],
        4096
    );
    let pending = approval::challenge(&client).await;
    let lost = error(&client, "visca_set_zoom", args).await;
    assert_eq!(lost["admitted"], true);
    assert_eq!(
        call(&client, "visca_cameras", json!({})).await["cameras"][0]["status"],
        "offline"
    );
    assert_eq!(
        call(&client, "visca_read", read("lectern")).await["value"],
        8192
    );
    approval::reject(&client, pending).await;
    for op in [first, lost] {
        error(&client, "visca_wait", json!({"operation":op["operation"]})).await;
    }
    server.shutdown().await.unwrap();
    timeout(BUDGET, peer).await.unwrap().unwrap();
}

#[tokio::test]
async fn a_slow_camera_cannot_block_an_independent_sony_udp_owner() {
    let tcp = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let udp = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let sony = SessionConfig::new(ProfileId::SonyFr7.spec().unwrap())
        .with_transport(TransportOptions::udp(udp.local_addr().unwrap().to_string()));
    let server = ViscaServer::builder()
        .connection(config(&tcp), [("lectern", CAMERA)])
        .connection(sony, [("wide", CAMERA)])
        .build()
        .unwrap();
    let client = connect(server.clone(), Operator::default(), false).await;
    let mut slow = Box::pin(client.call_tool(request("visca_read", read("lectern"))));
    let mut stream = tokio::select! {
        _=&mut slow=>panic!("waiting for a reply"),
        accepted=tcp.accept()=>accepted.unwrap().0,
    };
    receive(&mut stream, READ_ZOOM).await;
    let fast = tokio::spawn(async move {
        let mut buf = [0; 64];
        let (n, addr) = udp.recv_from(&mut buf).await.unwrap();
        assert_eq!(n, 13);
        assert_eq!(&buf[..4], &[1, 0x10, 0, 5]);
        assert_eq!(&buf[8..n], READ_ZOOM);
        buf[1] = 0x11;
        buf[3] = 7;
        buf[8..15].copy_from_slice(&[0x90, 0x50, 0, 0, 1, 0, 0xff]);
        udp.send_to(&buf[..15], addr).await.unwrap();
    });
    let wide = call(&client, "visca_read", read("wide")).await;
    assert_eq!(wide["camera"], "wide");
    assert_eq!(wide["value"], 16);
    fast.await.unwrap();
    stream
        .write_all(&[0x90, 0x50, 0, 0, 0, 1, 0xff])
        .await
        .unwrap();
    assert_eq!(slow.await.unwrap().structured_content.unwrap()["value"], 1);
    server.shutdown().await.unwrap();
}

#[tokio::test]
async fn shot_plan_reflects_the_connection_it_just_opened() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let server = ViscaServer::builder()
        .connection(config(&listener), [("lectern", CAMERA)])
        .build()
        .unwrap();
    let client = connect(server.clone(), Operator::default(), true).await;
    let peer = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        receive(&mut stream, READ_ZOOM).await;
        stream
            .write_all(&[0x90, 0x50, 1, 0, 0, 0, 0xff])
            .await
            .unwrap();
        stream
    });
    let prompt = timeout(
        BUDGET,
        client.get_prompt(GetPromptRequestParams::new("visca_shot_plan")),
    )
    .await
    .unwrap()
    .unwrap();
    let _stream = peer.await.unwrap();
    let cameras = call(&client, "visca_cameras", json!({})).await;
    server.shutdown().await.unwrap();
    let text = &prompt.messages[0].content.as_text().unwrap().text;
    let (_, json) = text.split_once('\n').unwrap();
    let data: Value = serde_json::from_str(json).unwrap();
    assert_eq!(data["reading"]["value"], 4096);
    assert_eq!(data["read_schema"]["maximum"], 32767);
    assert_eq!(data["write_schema"]["maximum"], 16384);
    assert_eq!(data["can_control"], false);
    assert_eq!(cameras["cameras"][0]["status"], "online");
    assert_eq!(data["status"], cameras["cameras"][0]["status"]);
}
