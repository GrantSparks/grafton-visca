use super::*;
use grafton_visca::{config::TransportKind, transport::AddressingMode};

const ZOOM_VALUE: &[u8] = &[0x90, 0x50, 0x01, 0, 0, 0, 0xff];

#[tokio::test(start_paused = true)]
async fn one_owner_serves_typed_and_erased_serial_targets_across_clients() {
    let fake = FakeCamera::new(|frame, reply| {
        let source = match frame[0] {
            0x81 => 0x90,
            0x82 => 0xa0,
            _ => panic!("unexpected address {frame:?}"),
        };
        if frame[1] == 0x09 {
            reply.reply([source, 0x50, 0, 0, 1, 2, 0xff]);
        } else {
            reply
                .reply([source, 0x41, 0xff])
                .reply([source, 0x51, 0xff]);
        }
    });
    let second = IndividualCameraId::CAMERA_2;
    let cfg = SessionConfig::from_compile_time::<PtzOpticsG2>()
        .unwrap()
        .with_target(second, ProfileId::GenericVisca)
        .unwrap();
    let wire = fake
        .async_wire()
        .with_addressing(AddressingMode::Serial)
        .with_transport_kind(TransportKind::Serial);
    let session = Session::open(wire, &cfg, TokioExecutor::from_current().unwrap())
        .await
        .unwrap();
    let typed = session.camera::<PtzOpticsG2>(CAMERA).unwrap();
    let erased = session.camera::<AnyProfile>(second).unwrap();
    let server = ViscaServer::builder()
        .camera("lectern", &typed)
        .camera("wide", &erased)
        .access(Access::Control)
        .build()
        .unwrap();
    let client = connect(server.clone(), Operator::default(), false).await;
    let other = connect(server.clone(), Operator::default(), true).await;
    let value = call(&client, "visca_read", read("wide")).await;
    assert_eq!(value["value"], 18);
    assert_eq!(value["uri"], "visca://cameras/wide/zoom");
    let answer = result(
        &other,
        "visca_set_zoom",
        json!({"camera":"lectern","position":4096}),
    )
    .await;
    assert_eq!(answer.content[1].as_resource_link().unwrap().uri, LECTERN);
    let move_result = answer.structured_content.unwrap();
    assert_eq!(move_result["status"], "applied");
    let observed = call(&client, "visca_read", read("lectern")).await;
    let tools = other.list_all_tools().await.unwrap();
    for (name, body) in [("visca_set_zoom", &move_result), ("visca_read", &observed)] {
        let schema = tools
            .iter()
            .find(|t| t.name == name)
            .unwrap()
            .output_schema
            .as_ref()
            .unwrap();
        assert!(jsonschema::is_valid(&json!(schema), body));
    }
    let attempt = error(
        &client,
        "visca_streaming",
        json!({"camera":"wide","action":"set_multicast","multicast":true}),
    )
    .await;
    assert_eq!(attempt["camera"], "wide");
    assert_eq!(
        fake.writes(),
        [
            vec![0x82, 0x09, 4, 0x47, 0xff],
            SET_ZOOM.to_vec(),
            READ_ZOOM.to_vec()
        ]
    );
    server.shutdown().await.unwrap();
    assert_eq!(fake.wires_dropped(), 0);
    assert_eq!(typed.zoom().position().await.unwrap().value(), 18);
    session.close().await.unwrap();
    assert_eq!(fake.wires_dropped(), 1);
}

#[tokio::test(start_paused = true)]
async fn tools_prompts_and_resources_share_inquiries_and_state_cache() {
    let fake = FakeCamera::new(|frame, reply| match frame {
        READ_ZOOM => {
            reply.reply(ZOOM_VALUE);
        }
        [0x81, 0x2a, 0x02, 0xa0, 4, 0xff] => {
            reply.reply([0x90, 0x50, 2, 0xff]);
        }
        [0x81, 0x0b, 1, 0x23, 1, 0xff] => {
            reply.reply([0x90, 0x41, 0xff]).reply([0x90, 0x51, 0xff]);
        }
        other => panic!("unplanned command {other:?}"),
    });
    let session = session(&fake).await;
    let server = server(&session);
    let client = connect(server.clone(), Operator::default(), true).await;
    let cached = json!({"group":"streaming","property":"multicast"});
    assert_eq!(
        call(&client, "visca_read", cached.clone()).await["status"],
        "unknown"
    );
    assert!(fake.writes().is_empty());
    call(
        &client,
        "visca_streaming",
        json!({"action":"set_multicast","multicast":true}),
    )
    .await;
    let read = call(&client, "visca_read", cached.clone()).await;
    assert_eq!(read["status"], "last_applied");
    assert_eq!(read["source"], "state_cache");
    assert_eq!(read["value"], true);
    assert_eq!(
        resource(&client, "visca://cameras/lectern/streaming").await["properties"]["multicast"],
        read
    );
    let prompt = client
        .get_prompt(
            GetPromptRequestParams::new("visca_preflight")
                .with_arguments(cached.as_object().unwrap().clone()),
        )
        .await
        .unwrap();
    assert!(prompt.messages[0]
        .content
        .as_text()
        .unwrap()
        .text
        .contains("last_applied"));
    assert_eq!(
        fake.writes(),
        [
            vec![0x81, 0x0b, 1, 0x23, 1, 0xff],
            vec![0x81, 0x2a, 0x02, 0xa0, 4, 0xff]
        ]
    );
    let read = call(
        &client,
        "visca_read",
        json!({"group":"zoom","property":"position"}),
    )
    .await;
    assert_eq!(read["value"], 4096);
    assert_eq!(
        resource(&client, LECTERN).await["properties"]["position"],
        read
    );
    let prompt = client
        .get_prompt(GetPromptRequestParams::new("visca_shot_plan"))
        .await
        .unwrap();
    assert!(prompt.messages[0]
        .content
        .as_text()
        .unwrap()
        .text
        .contains("\"value\":4096"));
    assert_eq!(&fake.writes()[2..], &[READ_ZOOM, READ_ZOOM, READ_ZOOM]);
    server.shutdown().await.unwrap();
    session.close().await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn custom_picture_effects_preserve_checked_codes_and_only_write_listed_values() {
    const READ: &[u8] = &[0x81, 9, 4, 0x63, 0xff];
    const WRITE: &[u8] = &[0x81, 1, 4, 0x63, 5, 0xff];
    let fake = FakeCamera::new(|frame, reply| match frame {
        READ => {
            reply.reply([0x90, 0x50, 7, 0xff]);
        }
        WRITE => {
            reply.reply([0x90, 0x41, 0xff]).reply([0x90, 0x51, 0xff]);
        }
        other => panic!("unexpected frame {other:?}"),
    });
    let mut profile = json!(ProfileId::PtzOpticsG2.spec().unwrap());
    profile["capabilities"]["profile_id"] = Value::Null;
    profile["capabilities"]["image"]["picture_effects"] = json!(["off", {"unknown":5}]);
    let session = Session::open(
        fake.async_wire(),
        &SessionConfig::new(serde_json::from_value(profile).unwrap()),
        TokioExecutor::from_current().unwrap(),
    )
    .await
    .unwrap();
    let server = ViscaServer::builder()
        .camera("custom", session.camera::<AnyProfile>(CAMERA).unwrap())
        .access(Access::Control)
        .build()
        .unwrap();
    let client = connect(server.clone(), Operator::default(), true).await;
    let caps = call(&client, "visca_capabilities", json!({"group":"image"})).await;
    let group = &caps;
    let write =
        &group["actions"]["set_picture_effect"]["input_schema"]["properties"]["picture_effect"];
    let args = |code| json!({"action":"set_picture_effect", "picture_effect":{"unknown":code}});
    discovery::validate(write, &args(5)["picture_effect"]);
    let observed = call(
        &client,
        "visca_read",
        json!({"group":"image","property":"picture_effect"}),
    )
    .await;
    assert_eq!(observed["value"], json!({"unknown":7}));
    discovery::validate(
        &group["properties"]["picture_effect"]["schema"],
        &observed["value"],
    );
    assert!(!jsonschema::is_valid(write, &observed["value"]));
    error(&client, "visca_image", args(7)).await;
    call(&client, "visca_image", args(5)).await;
    assert_eq!(fake.writes(), [READ, WRITE]);
    server.shutdown().await.unwrap();
    session.close().await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn raw_extension_accepts_only_the_host_reviewed_inquiry() {
    let fake = FakeCamera::new(|_, reply| {
        reply.reply(ZOOM_VALUE);
    });
    let session = session(&fake).await;
    let camera = session.camera::<AnyProfile>(CAMERA).unwrap();
    for bad in [
        SET_ZOOM,
        &[0x82, 9, 4, 0x47, 0xff],
        &[0x81, 9, 4, 0xff, 0x81, 1, 0xff],
        &[],
    ] {
        assert!(ViscaServer::builder()
            .camera("lectern", &camera)
            .raw_inquiry("lectern", "probe", bad)
            .build()
            .is_err());
    }
    let server = ViscaServer::builder()
        .camera("lectern", &camera)
        .access(Access::Control)
        .raw_inquiry("lectern", "probe", READ_ZOOM)
        .build()
        .unwrap();
    let client = connect(server.clone(), Operator::default(), false).await;
    error(
        &client,
        "visca_read",
        json!({"group":"raw","property":"probe","frame":[129,9,4,255]}),
    )
    .await;
    let raw = resource(&client, "visca://cameras/lectern/raw").await;
    assert_eq!(raw["properties"]["probe"]["status"], "explicit_only");
    assert!(
        fake.writes().is_empty(),
        "raw bytes require explicit selection"
    );
    let data = call(
        &client,
        "visca_read",
        json!({"group":"raw","property":"probe"}),
    )
    .await;
    assert_eq!(data["value"], json!([1, 0, 0, 0]));
    assert_eq!(fake.writes(), [READ_ZOOM]);
    server.shutdown().await.unwrap();
    session.close().await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn a_failed_refresh_labels_stale_data_without_claiming_a_fresh_result() {
    let mut first = true;
    let fake = FakeCamera::new(move |frame, reply| {
        assert_eq!(frame, READ_ZOOM);
        if first {
            reply.reply(ZOOM_VALUE);
            first = false;
        } else {
            reply.reply([0x90, 0x60, 0x02, 0xff]);
        }
    });
    let session = session(&fake).await;
    let server = server(&session);
    let client = connect(server.clone(), Operator::default(), false).await;
    let args = json!({"group":"zoom","property":"position"});
    assert_eq!(
        call(&client, "visca_read", args.clone()).await["status"],
        "fresh"
    );
    let stale = resource(&client, LECTERN).await;
    assert_eq!(stale["properties"]["position"]["status"], "stale");
    assert_eq!(stale["properties"]["position"]["value"], 4096);
    assert!(error(&client, "visca_read", args)
        .await
        .get("value")
        .is_none());
    server.shutdown().await.unwrap();
    session.close().await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn indexed_values_and_combined_image_state_use_the_public_property_shapes() {
    const FLIP: &[u8] = &[0x81, 9, 4, 0xa4, 0xff];
    let fake = FakeCamera::new(|frame, reply| match frame {
        SET_ZOOM => {
            reply.reply([0x90, 0x41, 0xff]).reply([0x90, 0x51, 0xff]);
        }
        READ_ZOOM => {
            reply.reply(ZOOM_VALUE);
        }
        FLIP => {
            reply.reply([0x90, 0x50, 3, 0xff]);
        }
        other => panic!("unexpected frame {other:?}"),
    });
    let session = session(&fake).await;
    let server = server(&session);
    let client = connect(server.clone(), Operator::default(), true).await;
    let normalized = json!({"domain":"optical","normalized":0.25});
    call(&client, "visca_set_zoom_normalized", normalized).await;
    let value = call(
        &client,
        "visca_read",
        json!({"group":"zoom","property":"normalized","domain":"optical"}),
    )
    .await;
    assert_eq!(value["arguments"], json!({"domain":"optical"}));
    assert_eq!(value["unit"], "unit_interval");
    assert_eq!(value["value"], 0.25);
    let mirrored = call(
        &client,
        "visca_read",
        json!({"group":"image","property":"mirror"}),
    )
    .await;
    assert_eq!(mirrored["value"], true);
    assert_eq!(mirrored["source"], "inquiry");
    assert_eq!(fake.writes(), [SET_ZOOM, READ_ZOOM, FLIP]);
    server.shutdown().await.unwrap();
    session.close().await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn g2_pan_tilt_discovery_moves_and_readbacks_share_the_calibrated_axes() {
    // Raw endpoints retain the original signed words +2448 and -432.
    const MOVE: &[u8] = &[0x81, 1, 6, 2, 1, 1, 0, 9, 9, 0, 15, 14, 5, 0, 0xff];
    const READ: &[u8] = &[0x81, 9, 6, 0x12, 0xff];
    let fake = FakeCamera::new(|frame, reply| match frame {
        MOVE => {
            reply.reply([0x90, 0x41, 0xff]).reply([0x90, 0x51, 0xff]);
        }
        READ => {
            reply.reply([0x90, 0x50, 0, 9, 9, 0, 15, 14, 5, 0, 0xff]);
        }
        other => panic!("unexpected frame {other:?}"),
    });
    let session = session(&fake).await;
    let server = server(&session);
    let client = connect(server.clone(), Operator::default(), true).await;
    let caps = call(&client, "visca_capabilities", json!({"group":"pan_tilt"})).await;
    let action = &caps["actions"]["set_position"];
    let axes = &action["input_schema"]["properties"]["position"]["properties"];
    let position = json!({"pan":axes["pan"]["maximum"],"tilt":axes["tilt"]["minimum"]});
    assert_eq!(
        position,
        json!({"pan":2448.0_f32/14.2,"tilt":-432.0_f32/15.5})
    );
    let tool = action["tool"].as_str().unwrap();
    let args = |position: Value| json!({"position":position,"speed":{"level":"slowest"}});
    error(&client, tool, args(json!({"pan":0,"tilt":90}))).await;
    assert!(fake.writes().is_empty());
    let moved = call(&client, tool, args(position.clone())).await;
    let read = follow(&client, &moved["next_call"]).await;
    assert_eq!(read["unit"], "degrees");
    assert_eq!(read["value"], position);
    assert!(read.get("write_warning").is_none());
    assert_eq!(fake.writes(), [MOVE, READ]);
    server.shutdown().await.unwrap();
    session.close().await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn pan_tilt_limit_updates_keep_the_same_corner_and_position_across_writes_and_cache() {
    let fake = FakeCamera::acking(1);
    let session = session(&fake).await;
    let server = server(&session);
    let client = connect(server.clone(), Operator::default(), false).await;
    let read_limit = json!({"group":"pan_tilt","property":"limit"});
    let limit = json!({"corner":"down_left","position":{"pan":0.0,"tilt":0.0}});
    let caps = call(
        &client,
        "visca_capabilities",
        json!({"group":"pan_tilt", "property":"limit"}),
    )
    .await;
    let shape = &caps["properties"]["limit"]["schema"];
    let set = json!({"action":"set_limit","limit":limit});
    for position in [
        json!(null),
        json!([0.0, 0.0]),
        json!({"pan":0,"tilt":0,"extra":1}),
    ] {
        let mut invalid = set.clone();
        invalid["limit"]["position"] = position;
        error(&client, "visca_pan_tilt", invalid).await;
    }
    assert!(fake.writes().is_empty());
    call(&client, "visca_pan_tilt", set).await;
    let applied = call(&client, "visca_read", read_limit.clone()).await;
    assert_eq!(applied["status"], "last_applied");
    assert_eq!(applied["value"], limit);
    super::discovery::validate(shape, &applied["value"]);
    call(
        &client,
        "visca_pan_tilt",
        json!({"action":"clear_limit","corner":"down_left"}),
    )
    .await;
    let cleared = call(&client, "visca_read", read_limit).await;
    assert_eq!(
        cleared["value"],
        json!({"corner":"down_left","position":null})
    );
    super::discovery::validate(shape, &cleared["value"]);
    assert_eq!(
        fake.writes(),
        [
            [0x81, 1, 6, 7, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0xff],
            [0x81, 1, 6, 7, 1, 0, 7, 15, 15, 15, 7, 15, 15, 15, 0xff],
        ]
    );
    server.shutdown().await.unwrap();
    session.close().await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn stop_deadlines_are_independent_per_serial_target_and_axis() {
    use fake_camera::{FOCUS_STOP, ZOOM_STOP, ZOOM_TELE};
    let fake = FakeCamera::new(|frame, reply| {
        let address = if frame[0] == 0x81 { 0x90 } else { 0xa0 };
        reply
            .reply([address, 0x41, 0xff])
            .reply([address, 0x51, 0xff]);
    });
    let other = IndividualCameraId::CAMERA_2;
    let config = SessionConfig::from_compile_time::<PtzOpticsG2>()
        .unwrap()
        .with_target(other, ProfileId::PtzOpticsG2)
        .unwrap();
    let wire = fake
        .async_wire()
        .with_addressing(AddressingMode::Serial)
        .with_transport_kind(TransportKind::Serial);
    let session = Session::open(wire, &config, TokioExecutor::from_current().unwrap())
        .await
        .unwrap();
    let server = ViscaServer::builder()
        .camera("lectern", session.camera::<AnyProfile>(CAMERA).unwrap())
        .camera("wide", session.camera::<AnyProfile>(other).unwrap())
        .access(Access::Control)
        .build()
        .unwrap();
    let a = connect(server.clone(), Operator::default(), false).await;
    let b = connect(server.clone(), Operator::default(), true).await;
    let mut zoom = Box::pin(call(
        &a,
        "visca_drive_zoom",
        json!({"camera":"lectern","direction":"in","duration_ms":2000}),
    ));
    let mut focus = Box::pin(call(
        &b,
        "visca_drive_focus",
        json!({"camera":"lectern","direction":"far","duration_ms":700}),
    ));
    let clock = TokioExecutor::from_current().unwrap();
    tokio::select! {
        _=fake.wait_for_writes_async(&clock,1)=>{},
        _=&mut zoom=>panic!("zoom ended early"),
    }
    tokio::select! {
        _=fake.wait_for_writes_async(&clock,2)=>{},
        _=&mut focus=>panic!("focus ended early"),
    }
    let moved = call(
        &b,
        "visca_set_zoom",
        json!({"camera":"wide","position":4096}),
    )
    .await;
    assert_eq!(moved["status"], "applied");
    assert_eq!(focus.await["halt_report"]["focus"]["status"], "applied");
    assert_eq!(zoom.await["halt_report"]["zoom"]["status"], "applied");
    let mut other_move = SET_ZOOM.to_vec();
    other_move[0] = 0x82;
    assert_eq!(
        fake.writes(),
        [
            ZOOM_TELE,
            &[0x81, 1, 4, 8, 2, 0xff],
            &other_move,
            FOCUS_STOP,
            ZOOM_STOP
        ]
    );
    server.shutdown().await.unwrap();
    session.close().await.unwrap();
}
