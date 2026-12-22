use super::*;
use std::process::Stdio;
use tokio::process::{Child, Command};

pub(super) fn command() -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_grafton-visca-mcp"));
    cmd.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    cmd
}

async fn stdio(child: &mut Child, modern: bool) -> Client {
    let transport = (child.stdout.take().unwrap(), child.stdin.take().unwrap());
    timeout(
        BUDGET,
        Operator::default().serve_with_lifecycle(transport, mode(modern)),
    )
    .await
    .unwrap()
    .unwrap()
}

#[tokio::test]
async fn stdio_discovers_offline_and_keeps_stdout_for_protocol() {
    for modern in [false, true] {
        let mut child = command()
            .args(["--camera", "lectern", "ptzoptics_g2", "tcp", "127.0.0.1:1"])
            .spawn()
            .unwrap();
        let client = stdio(&mut child, modern).await;
        let list = call(&client, "visca_cameras", json!({})).await;
        assert_eq!(list["cameras"][0]["status"], "unconnected");
        assert_eq!(list["cameras"][0]["access"], "read_only");
        let tools = client.list_all_tools().await.unwrap();
        assert!(!tools.iter().any(|t| t.name == "visca_set_zoom"));
        let error = error(
            &client,
            "visca_read",
            json!({"group":"zoom","property":"position"}),
        )
        .await;
        assert!(!error.to_string().contains("127.0.0.1"));
        assert_eq!(error["uri"], LECTERN);
        assert_eq!(error["unit"], "position_code");
        assert_eq!(error["source"], "inquiry");
        assert!(error.get("value").is_none());
        assert_eq!(
            call(&client, "visca_cameras", json!({})).await["cameras"][0]["status"],
            "offline"
        );
        client.cancel().await.unwrap();
        let output = timeout(BUDGET, child.wait_with_output())
            .await
            .unwrap()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        assert!(output.stdout.is_empty());
    }
}

#[cfg(feature = "transport-serial-tokio")]
#[tokio::test]
async fn stdio_registers_every_address_on_a_serial_bus_without_opening_it() {
    let mut child = command()
        .args([
            "--camera",
            "lectern",
            "ptzoptics_g2",
            "serial",
            "/dev/ttyUSB0",
            "9600",
            "1",
        ])
        .args([
            "--camera",
            "wide",
            "ptzoptics_g2",
            "serial",
            "/dev/ttyUSB0",
            "9600",
            "2",
        ])
        .spawn()
        .unwrap();
    let client = stdio(&mut child, true).await;
    let list = call(&client, "visca_cameras", json!({})).await;
    for (index, camera) in ["lectern", "wide"].iter().enumerate() {
        let entry = &list["cameras"][index];
        assert_eq!(entry["camera"], *camera);
        assert_eq!(entry["target"], index + 1);
        assert_eq!(entry["status"], "unconnected");
    }
    assert!(!list.to_string().contains("/dev/"));
    client.cancel().await.unwrap();
    assert!(timeout(BUDGET, child.wait())
        .await
        .unwrap()
        .unwrap()
        .success());
}

#[tokio::test]
async fn reject_ambiguous_or_exposed_configuration() {
    for args in [
        vec![
            "--simulate",
            "--camera",
            "one",
            "ptzoptics_g2",
            "tcp",
            "127.0.0.1",
        ],
        vec!["--simulate", "--http", "0.0.0.0:8080"],
        vec!["--camera", "one", "sony_fr7", "tcp", "127.0.0.1"],
        vec![
            "--camera",
            "one",
            "ptzoptics_g2",
            "tcp",
            "127.0.0.1",
            "--camera",
            "two",
            "ptzoptics_g2",
            "tcp",
            "127.0.0.1:5678",
        ],
        vec!["--name", "unregistered"],
        vec![],
    ] {
        let output = timeout(BUDGET, command().args(&args).output())
            .await
            .unwrap()
            .unwrap();
        assert!(
            !output.status.success() && output.stdout.is_empty() && !output.stderr.is_empty(),
            "{args:?} {output:?}"
        );
    }
}

#[cfg(feature = "test-utils")]
#[tokio::test(start_paused = true)]
async fn rehearsal_answers_every_advertised_inquiry_and_reads_back_camera_settings() {
    let session = Session::open(
        grafton_visca::testing::ViscaCameraSimulator::default(),
        &SessionConfig::from_compile_time::<PtzOpticsG2>().unwrap(),
        TokioExecutor::from_current().unwrap(),
    )
    .await
    .unwrap();
    let server = server(&session);
    let client = connect(server.clone(), Operator::default(), false).await;
    let index = call(&client, "visca_capabilities", json!({})).await;
    for group in index["groups"].as_object().unwrap().keys() {
        let details = call(&client, "visca_capabilities", json!({"group":group})).await;
        for property in details["properties"].as_object().unwrap().values() {
            if property["source"] == "inquiry" {
                let reading = follow(&client, &property["example"]).await;
                assert_eq!(reading["status"], "fresh");
                assert_eq!(reading["unit"], property["unit"]);
                assert!(
                    jsonschema::is_valid(&property["schema"], &reading["value"]),
                    "{reading}"
                );
            }
        }
    }
    for (group, key, value) in [
        ("exposure", "anti_flicker", json!("hz60")),
        ("image", "flip", json!(true)),
        ("image", "gamma", json!(4)),
        ("image", "sharpness_mode", json!("manual")),
        ("image", "sharpness", json!(12)),
        ("white_balance", "sensitivity", json!("low")),
        ("white_balance", "red_gain", json!(238)),
        ("white_balance", "red_tuning", json!(10)),
        ("white_balance", "blue_gain", json!(65)),
        ("white_balance", "blue_tuning", json!(-5)),
    ] {
        let action = format!("set_{key}");
        let tool = index["groups"][group]["actions"][&action].as_str().unwrap();
        let written = call(&client, tool, json!({"action":action,(key):value})).await;
        let reading = follow(&client, &written["next_call"]).await;
        assert_eq!(reading["property"], key);
        assert_eq!(reading["value"], value, "{group}.{key}");
    }
    // Both gains must survive subsequent tuning changes.
    for (key, gain) in [("red_gain", 238), ("blue_gain", 65)] {
        let args = json!({"group":"white_balance", "property":key});
        assert_eq!(call(&client, "visca_read", args).await["value"], gain);
    }
    server.shutdown().await.unwrap();
    session.close().await.unwrap();
}

#[cfg(feature = "test-utils")]
fn simulation() -> Command {
    let mut cmd = command();
    cmd.env("VISCA_CAMERA_ADDR", "invalid live default").args([
        "--simulate",
        "--name",
        "lectern",
        "--name",
        "wide",
        "--control",
        "--confirm",
        "all",
        "--workflow-skill",
    ]);
    cmd
}

#[cfg(feature = "test-utils")]
async fn rehearse(client: &Client) {
    // Treat the guide as the client. Run each tools/call params object
    // verbatim against this peer's discovery and the real simulator.
    let tools = client.list_all_tools().await.unwrap();
    let mut forms = client.service().forms.subscribe();
    let mut replies = Vec::new();
    let requests = include_str!("../../../docs/mcp.md")
        .split("```jsonl\n")
        .skip(1)
        .flat_map(|s| s.split_once("```").unwrap().0.lines());
    for line in requests {
        let params: Value = serde_json::from_str(line).unwrap();
        let name = params["name"].as_str().unwrap();
        let args = params["arguments"].clone();
        let tool = tools.iter().find(|t| t.name == name).unwrap();
        discovery::validate(&json!(tool.input_schema), &args);
        let reply = call(client, name, args).await;
        discovery::validate(&json!(tool.output_schema), &reply);
        replies.push(reply);
    }
    let [cameras, wide, caps, read_caps, before, written, checked, stopped] = replies.as_slice()
    else {
        panic!("expected the eight documented calls");
    };
    assert_eq!(cameras["cameras"].as_array().unwrap().len(), 2);
    assert_eq!(wide["camera"], "wide");
    assert_eq!(caps["group"], "zoom");
    let zoom = caps;
    assert_eq!(zoom["uri"], "visca://cameras/lectern/capabilities");
    assert_eq!(read_caps["properties"]["position"]["unit"], "position_code");
    assert_eq!(
        read_caps["properties"]["position"]["example"],
        written["next_call"]
    );
    assert_eq!(
        zoom["actions"]["set_position"]["verification"],
        written["verification"]
    );
    assert_eq!(zoom["actions"]["set_position"]["confirmation"], true);
    assert_eq!(written["requested"], json!({"position":4096}));
    assert!(
        zoom["actions"]["set_position"]["input_schema"]["properties"]["position"]["maximum"]
            .as_u64()
            .unwrap()
            >= 4096
    );
    assert_eq!(before["value"], 0);
    assert_eq!(before["status"], "fresh");
    let message = timeout(BUDGET, forms.recv()).await.unwrap().unwrap();
    assert_eq!(message, "Move zoom on lectern to position code 4096?");
    assert_eq!(written["status"], "applied");
    assert_eq!(written["uri"], LECTERN);
    assert_eq!(written["rest"], "unverified");
    assert_eq!(checked["value"], 4096);
    assert_eq!(checked["status"], "fresh");
    assert_eq!(call(client, "visca_read", read("wide")).await["value"], 0);
    let wait = json!({"camera":"lectern","operation":written["operation"],"wait":"settled"});
    let wait_tool = tools.iter().find(|t| t.name == "visca_wait").unwrap();
    discovery::validate(&json!(wait_tool.input_schema), &wait);
    let observed = call(client, "visca_wait", wait).await;
    discovery::validate(&json!(wait_tool.output_schema), &observed);
    assert_eq!(observed["status"], "settled");
    assert_eq!(
        resource(client, LECTERN).await["properties"]["position"],
        *checked
    );
    let args = json!({"camera":"lectern","position":"4096"});
    let prompt = client
        .get_prompt(
            GetPromptRequestParams::new("visca_shot_plan")
                .with_arguments(args.as_object().unwrap().clone()),
        )
        .await
        .unwrap();
    assert!(prompt.messages[0]
        .content
        .as_text()
        .unwrap()
        .text
        .contains("\"value\":4096"));
    assert_eq!(stopped["halt_report"]["zoom"]["status"], "applied");
    assert!(forms.try_recv().is_err(), "STOP bypasses confirmation");
}

#[cfg(feature = "test-utils")]
#[tokio::test]
async fn simulated_stdio_rehearses_both_client_lifecycles() {
    for modern in [false, true] {
        let mut child = simulation().spawn().unwrap();
        let client = stdio(&mut child, modern).await;
        rehearse(&client).await;
        client.cancel().await.unwrap();
        let status = timeout(BUDGET, child.wait()).await.unwrap().unwrap();
        assert!(status.success());
    }
}

#[cfg(feature = "mcp-http")]
async fn http(uri: String, modern: bool) -> Client {
    let transport = rmcp::transport::StreamableHttpClientTransport::from_uri(uri);
    timeout(
        BUDGET,
        Operator::default().serve_with_lifecycle(transport, mode(modern)),
    )
    .await
    .unwrap()
    .unwrap()
}

#[cfg(all(feature = "test-utils", feature = "mcp-http"))]
async fn simulated_http() -> (Child, String) {
    use tokio::io::{AsyncBufReadExt, BufReader};
    let mut child = simulation()
        .args(["--http", "127.0.0.1:0"])
        .spawn()
        .unwrap();
    let mut lines = BufReader::new(child.stderr.take().unwrap()).lines();
    let line = timeout(BUDGET, lines.next_line())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    let uri = line
        .strip_prefix("Listening at ")
        .expect("printed local URL");
    (child, uri.to_owned())
}

#[cfg(all(feature = "test-utils", feature = "mcp-http"))]
#[tokio::test]
async fn http_distinguishes_accepted_notifications_from_completed_session_deletion() {
    use axum::http::StatusCode;
    use grafton_visca_test_support::HttpClient;
    let (mut child, uri) = simulated_http().await;
    let client = HttpClient::builder().timeout(BUDGET).build().unwrap();
    let post = || {
        client
            .post(&uri)
            .header("accept", "application/json, text/event-stream")
    };
    let init = post()
        .json(&json!({
            "jsonrpc":"2.0", "method":"initialize", "id":1,
            "params":{"protocolVersion":"2025-11-25","capabilities":{},
                "clientInfo":{"name":"http-test","version":"1.0"}}
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(init.status(), StatusCode::OK);
    let id = init.headers()["mcp-session-id"].clone();
    assert!(init.text().await.unwrap().contains("2025-11-25"));
    let notification = post()
        .header("mcp-session-id", &id)
        .header("mcp-protocol-version", "2025-11-25")
        .json(&json!({"jsonrpc":"2.0","method":"notifications/initialized"}))
        .send()
        .await
        .unwrap();
    assert_eq!(notification.status(), StatusCode::ACCEPTED);
    let deleted = client
        .delete(&uri)
        .header("mcp-session-id", id)
        .header("mcp-protocol-version", "2025-11-25")
        .send()
        .await
        .unwrap();
    assert_eq!(deleted.status(), StatusCode::NO_CONTENT);
    assert!(deleted.bytes().await.unwrap().is_empty());
    child.kill().await.unwrap();
}

#[cfg(all(feature = "test-utils", feature = "mcp-http"))]
#[tokio::test]
async fn standalone_http_rehearses_both_client_lifecycles() {
    for modern in [false, true] {
        let (mut child, uri) = simulated_http().await;
        let client = http(uri.clone(), modern).await;
        let second = http(uri, !modern).await;
        rehearse(&client).await;
        let read = call(
            &second,
            "visca_read",
            json!({"camera":"lectern","group":"zoom","property":"position"}),
        )
        .await;
        assert_eq!(read["value"], 4096, "clients share the camera");
        client.cancel().await.unwrap();
        second.cancel().await.unwrap();
        child.kill().await.unwrap();
    }
}

#[cfg(feature = "mcp-http")]
#[tokio::test]
#[allow(deprecated)]
async fn http_updates_and_cancellation_are_scoped_to_each_client() {
    use fake_camera::{ZOOM_STOP, ZOOM_TELE};
    let fake = FakeCamera::new(|frame, answer| {
        if frame == READ_ZOOM {
            answer.reply([0x90, 0x50, 0, 0, 0, 0, 0xff]);
        } else {
            answer.reply([0x90, 0x41, 0xff]).reply([0x90, 0x51, 0xff]);
        }
    });
    let session = session(&fake).await;
    let server = server(&session);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/mcp", listener.local_addr().unwrap());
    let (close, closed) = tokio::sync::oneshot::channel();
    let http_server = server.clone();
    let task = tokio::spawn(async move {
        http_server
            .serve_http(listener, async {
                let _ = closed.await;
            })
            .await
    });
    let legacy = http(url.clone(), false).await;
    let modern = http(url, true).await;
    let mut updates = legacy.service().updates.subscribe();
    legacy
        .subscribe(SubscribeRequestParams::new(LECTERN))
        .await
        .unwrap();
    assert_eq!(
        timeout(BUDGET, updates.recv()).await.unwrap().unwrap(),
        LECTERN
    );
    let mut subscription = modern
        .listen(
            SubscriptionFilter::builder()
                .resource_subscription(LECTERN)
                .build(),
        )
        .await
        .unwrap();
    let note = timeout(BUDGET, subscription.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    let ServerNotification::ResourceUpdatedNotification(note) = note else {
        panic!("expected URI")
    };
    assert_eq!(note.params.uri, LECTERN);
    subscription.cancel().await.unwrap();
    legacy
        .unsubscribe(UnsubscribeRequestParams::new(LECTERN))
        .await
        .unwrap();
    for client in [&legacy, &modern] {
        let mut drive = Box::pin(client.call_tool(request(
            "visca_drive_zoom",
            json!({"direction":"in","duration_ms":10000}),
        )));
        let count = fake
            .writes()
            .iter()
            .filter(|w| w.as_slice() == ZOOM_TELE)
            .count();
        let started = async {
            while fake
                .writes()
                .iter()
                .filter(|w| w.as_slice() == ZOOM_TELE)
                .count()
                == count
            {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        };
        tokio::select! {
            reply=&mut drive=>panic!("unexpected early response: {reply:?}"),
            outcome=timeout(Duration::from_secs(3),started)=>outcome.unwrap(),
        }
        drop(drive);
        timeout(Duration::from_secs(3), async {
            while fake
                .writes()
                .iter()
                .filter(|w| w.as_slice() == ZOOM_STOP)
                .count()
                <= count
            {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("STOP follows cancellation");
    }
    legacy.cancel().await.unwrap();
    modern.cancel().await.unwrap();
    close.send(()).unwrap();
    timeout(BUDGET, task)
        .await
        .expect("HTTP shutdown")
        .unwrap()
        .unwrap();
    server.shutdown().await.unwrap();
    session.close().await.unwrap();
}
