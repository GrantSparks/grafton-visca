//! An operator with only tools/list and tools/call can complete the same
//! workflow in a fresh process or a host. A literal TCP peer counts every
//! command independently of the MCP schemas and camera simulator.

use super::*;
use rmcp::handler::server::router::Router;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
    sync::oneshot,
};

#[derive(Clone, Copy, Debug)]
enum Entry {
    Stdio,
    #[cfg(feature = "mcp-http")]
    Http,
    Mounted,
    Routes,
}

async fn exercise(client: &Client, access: Access, release: oneshot::Sender<()>) {
    let tools = client.list_all_tools().await.unwrap();
    let lookup = |name: &str| tools.iter().find(|t| t.name == name).unwrap();
    let inspect = "visca_capabilities";
    let cameras = call(client, "visca_cameras", json!({})).await;
    let list = cameras["cameras"].as_array().unwrap();
    assert_eq!(list.len(), 2);
    let camera = &list.iter().find(|c| c["camera"] == "lectern").unwrap()["camera"];
    let index = call(client, inspect, json!({"camera":camera})).await;
    assert_eq!(index["access"], json!(access));
    assert_eq!(index["status"], "unconnected");
    let group = &index["groups"]["zoom"];
    assert!(group["properties"]
        .as_array()
        .unwrap()
        .contains(&json!("position")));
    let property = call(
        client,
        inspect,
        json!({"camera":camera,"group":"zoom","property":"position"}),
    )
    .await;
    let read = &property["properties"]["position"]["example"];
    let before = follow(client, read).await;
    assert_eq!(before["camera"], *camera);
    assert_eq!(before["status"], "fresh");
    assert_eq!(before["value"], 0);
    assert_eq!(before["unit"], "position_code");
    if access == Access::ReadOnly {
        assert_eq!(group["actions"], json!({}));
        assert!(tools
            .iter()
            .all(|t| t.annotations.as_ref().unwrap().read_only_hint == Some(true)));
        let request = request("visca_set_zoom", json!({"camera":camera,"position":4096}));
        // A host with selected routes has no route at all for this tool.
        match client.call_tool(request).await {
            Ok(response) => assert_eq!(response.is_error, Some(true)),
            Err(rmcp::service::ServiceError::McpError(error)) => {
                assert_eq!(error.code, ErrorCode::INVALID_PARAMS)
            }
            other => panic!("expected refusal, received {other:?}"),
        }
        return;
    }

    let detail = call(
        client,
        inspect,
        json!({"camera":camera,"group":"zoom","action":"set_position"}),
    )
    .await;
    let action = &detail["actions"]["set_position"];
    let name = action["tool"].as_str().unwrap();
    assert_eq!(group["actions"]["set_position"], name);
    let shape = &action["input_schema"]["properties"]["position"];
    assert_eq!(shape["x-unit"], before["unit"]);
    assert!(shape["maximum"].as_u64().unwrap() >= 4096);
    assert_eq!(action["verification"]["call"], *read);
    let mut args = action["example"]["arguments"].clone();
    args["position"] = json!(55555);
    let invalid = error(client, name, args.clone()).await;
    assert_eq!(invalid["error"]["expected"], *shape);
    assert_eq!(follow(client, &invalid["next_call"]).await, detail);
    let mut forms = client.service().forms.subscribe();
    let store = call(
        client,
        inspect,
        json!({"camera":camera,"group":"presets","action":"store"}),
    )
    .await;
    let store = &store["actions"]["store"];
    assert_eq!(store["confirmation"], true);
    let declined = error(
        client,
        store["tool"].as_str().unwrap(),
        json!({"camera":camera,"preset":3}),
    )
    .await;
    assert_eq!(declined["camera"], *camera);
    assert!(declined["error"]["message"]
        .as_str()
        .unwrap()
        .contains("No write was sent"));
    assert!(forms.try_recv().unwrap().contains("overwrite"));
    args["position"] = json!(4096.0);
    args["timeout_ms"] = json!(150.0);
    discovery::validate(&json!(lookup(name).input_schema), &args);
    let pending = error(client, name, args).await;
    discovery::validate(&json!(lookup(name).output_schema), &pending);
    assert_eq!(pending["status"], "observation_timeout");
    assert_eq!(pending["applied"], false);
    assert_eq!(
        pending["next_call"]["arguments"]["operation"],
        pending["operation"]
    );
    assert_eq!(pending["next_call"]["arguments"]["camera"], *camera);
    assert_eq!(pending["next_call"]["name"], "visca_wait");
    release.send(()).unwrap();
    let applied = follow(client, &pending["next_call"]).await;
    assert_eq!(applied["status"], "applied");
    assert_eq!(applied["requested"], json!({"position":4096}));
    assert_eq!(applied["operation"], pending["operation"]);
    assert_eq!(applied["unit"], before["unit"]);
    assert_eq!(applied["rest"], "unverified");
    assert_eq!(applied["next_call"], *read);
    let verified = follow(client, &applied["next_call"]).await;
    assert_eq!(verified["camera"], *camera);
    assert_eq!(verified["status"], "fresh");
    assert_eq!(verified["value"], applied["requested"]["position"]);
    assert_eq!(verified["unit"], applied["unit"]);
    assert!(forms.try_recv().is_err());
}

async fn run(
    entry: Entry,
    modern: bool,
    access: Access,
    cameras: [&TcpListener; 2],
    release: oneshot::Sender<()>,
) {
    let user = Operator {
        approve: Some(false),
        ..Operator::default()
    };
    if matches!(entry, Entry::Mounted | Entry::Routes) {
        let server = ViscaServer::builder()
            .connection(connections::config(cameras[0]), [("lectern", CAMERA)])
            .connection(connections::config(cameras[1]), [("wide", CAMERA)])
            .access(access)
            .confirmation(Confirmation::Persistent)
            .build()
            .unwrap();
        let client = if matches!(entry, Entry::Mounted) {
            connect(server.mount(host::Empty), user, modern).await
        } else {
            let mut router = Router::new(host::Empty);
            router.tool_router.merge(server.tool_router());
            connect(router, user, modern).await
        };
        exercise(&client, access, release).await;
        client.cancel().await.unwrap();
        server.shutdown().await.unwrap();
        return;
    }

    let mut cmd = transport::command();
    for (listener, name) in cameras.iter().zip(["lectern", "wide"]) {
        cmd.args([
            "--camera",
            name,
            "ptzoptics_g2",
            "tcp",
            &listener.local_addr().unwrap().to_string(),
        ]);
    }
    if access == Access::Control {
        cmd.args(["--control", "--confirm", "persistent"]);
    }
    #[cfg(feature = "mcp-http")]
    if matches!(entry, Entry::Http) {
        use tokio::io::{AsyncBufReadExt, BufReader};
        let mut child = cmd.args(["--http", "127.0.0.1:0"]).spawn().unwrap();
        let mut lines = BufReader::new(child.stderr.take().unwrap()).lines();
        let line = lines.next_line().await.unwrap().unwrap();
        let url = line.strip_prefix("Listening at ").unwrap().to_owned();
        let http = rmcp::transport::StreamableHttpClientTransport::from_uri(url);
        let client = user.serve_with_lifecycle(http, mode(modern)).await.unwrap();
        exercise(&client, access, release).await;
        client.cancel().await.unwrap();
        child.kill().await.unwrap();
        return;
    }
    let mut child = cmd.spawn().unwrap();
    let stream = (child.stdout.take().unwrap(), child.stdin.take().unwrap());
    let client = user
        .serve_with_lifecycle(stream, mode(modern))
        .await
        .unwrap();
    exercise(&client, access, release).await;
    client.cancel().await.unwrap();
    assert!(child.wait().await.unwrap().success());
}

async fn camera(listener: &TcpListener, access: Access, release: oneshot::Receiver<()>) {
    let (mut stream, _) = listener.accept().await.unwrap();
    connections::receive(&mut stream, READ_ZOOM).await;
    stream
        .write_all(&[0x90, 0x50, 0, 0, 0, 0, 0xff])
        .await
        .unwrap();
    if access == Access::Control {
        connections::receive(&mut stream, SET_ZOOM).await;
        stream.write_all(&[0x90, 0x41, 0xff]).await.unwrap();
        release.await.unwrap();
        stream.write_all(&[0x90, 0x51, 0xff]).await.unwrap();
        connections::receive(&mut stream, READ_ZOOM).await;
        stream
            .write_all(&[0x90, 0x50, 1, 0, 0, 0, 0xff])
            .await
            .unwrap();
    }
    let mut extra = vec![];
    stream.read_to_end(&mut extra).await.unwrap();
    assert!(extra.is_empty(), "unexpected camera command {extra:?}");
}

#[tokio::test]
async fn discover_read_act_and_verify_without_replay_or_broadcast() {
    for entry in [
        Entry::Stdio,
        #[cfg(feature = "mcp-http")]
        Entry::Http,
        Entry::Mounted,
        Entry::Routes,
    ] {
        for modern in [false, true] {
            for access in [Access::ReadOnly, Access::Control] {
                let lectern = TcpListener::bind("127.0.0.1:0").await.unwrap();
                let wide = TcpListener::bind("127.0.0.1:0").await.unwrap();
                let (release, wait) = oneshot::channel();
                let workflow = async {
                    tokio::join!(
                        run(entry, modern, access, [&lectern, &wide], release),
                        camera(&lectern, access, wait),
                    );
                };
                tokio::select! {
                    biased;
                    _=wide.accept()=>panic!("another camera was contacted"),
                    result=timeout(BUDGET,workflow)=>result.unwrap_or_else(|_|panic!("timed out {entry:?} {modern} {access:?}")),
                }
            }
        }
    }
}
