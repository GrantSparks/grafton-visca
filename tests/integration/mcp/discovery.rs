use super::*;
use grafton_visca::{config::TransportOptions, profiles::ProfileSpec};
use grafton_visca_test_support::profile_fixtures::CombinedZoomTypedSupport;

fn lazy(profile: ProfileSpec, endpoint: &str) -> SessionConfig {
    SessionConfig::new(profile).with_transport(TransportOptions::tcp(endpoint))
}

pub(super) fn validate(schema: &Value, data: &Value) {
    if let Err(error) = jsonschema::validator_for(schema)
        .expect("valid schema")
        .validate(data)
    {
        panic!("{data} does not match its advertised schema: {error}");
    }
}

#[tokio::test]
async fn profiles_tools_and_examples_are_exact_without_connecting() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap().to_string();
    let g2 = lazy(ProfileId::PtzOpticsG2.spec().unwrap(), &address);
    let custom = lazy(
        ProfileSpec::from_compile_time::<CombinedZoomTypedSupport>().unwrap(),
        "192.0.2.1",
    );
    let sony = SessionConfig::new(ProfileId::SonyFr7.spec().unwrap())
        .with_transport(TransportOptions::udp("192.0.2.2"));
    let server = ViscaServer::builder()
        .access(Access::Control)
        .connection(g2, [("lectern", CAMERA)])
        .connection(sony, [("wide", CAMERA)])
        .connection(custom, [("custom", CAMERA)])
        .workflow_skill(true)
        .build()
        .unwrap();
    let client = connect(server.clone(), Operator::default(), true).await;
    let tools = client.list_all_tools().await.unwrap();
    let cameras = call(&client, "visca_cameras", json!({})).await;
    let caps = call(&client, "visca_capabilities", json!({"camera":"lectern"})).await;
    let wide = call(&client, "visca_capabilities", json!({"camera":"wide"})).await;
    let custom = call(&client, "visca_capabilities", json!({"camera":"custom"})).await;
    assert_eq!(cameras["cameras"].as_array().unwrap().len(), 3);
    assert!(!cameras.to_string().contains("127.0.0.1"));
    assert_eq!(caps["status"], "unconnected");
    let zoom = call(
        &client,
        "visca_capabilities",
        json!({"camera":"lectern","noun":"zoom"}),
    )
    .await;
    assert_eq!(zoom["nouns"], json!({"zoom":caps["nouns"]["zoom"]}));
    assert_eq!(zoom["motion"], caps["motion"]);
    assert_eq!(zoom["facts"], caps["facts"]);
    error(
        &client,
        "visca_capabilities",
        json!({"camera":"lectern","noun":"nd_filter"}),
    )
    .await;
    assert_eq!(
        caps["nouns"]["zoom"]["properties"]["position"]["schema"]["maximum"],
        0x7fff
    );
    assert_eq!(
        caps["motion"]["stop_axes"],
        json!(["pan_tilt", "zoom", "focus"])
    );
    assert_eq!(
        caps["motion"]["actions"]["wait_until_idle"]["arguments"]["timeout_ms"]["default"],
        5000
    );
    assert_eq!(
        caps["nouns"]["zoom"]["actions"]["set_position"]["arguments"]["timeout_ms"]["default"],
        5000
    );
    assert_eq!(custom["profile"], "custom");
    assert_eq!(
        custom["nouns"]["zoom"]["actions"]["set_position"]["arguments"]["position"]["maximum"],
        0x7000
    );
    assert_eq!(wide["profile"], "sony_fr7");
    assert!(!wide["nouns"]["nd_filter"].is_null());
    assert!(caps["nouns"]["nd_filter"].is_null());
    for t in &tools {
        let schema = json!(t.input_schema);
        let validator = jsonschema::validator_for(&schema).expect("valid tool schema");
        let examples = schema["examples"].as_array().unwrap();
        assert!(!examples.is_empty());
        for args in examples {
            if let Err(e) = validator.validate(args) {
                panic!("{} {args} {e}", t.name);
            }
            let mut copy = args.clone();
            copy["address"] = json!("127.0.0.1");
            assert!(!validator.is_valid(&copy));
            if t.name != "visca_cameras" {
                let mut copy = args.clone();
                copy.as_object_mut().unwrap().remove("camera");
                assert!(!validator.is_valid(&copy), "{} must require camera", t.name);
            }
        }
        let output = json!(t.output_schema.as_ref().unwrap());
        assert!(jsonschema::validator_for(&output).is_ok());
        if t.name == "visca_cameras" {
            validate(&output, &cameras);
        }
        if t.name == "visca_capabilities" {
            validate(&output, &caps);
        }
        if matches!(t.name.as_ref(), "visca_power" | "visca_zoom") {
            for field in ["operation", "settlement", "halt_report"] {
                assert_eq!(
                    output["properties"].get(field).is_some(),
                    t.name == "visca_zoom",
                    "{} output field {field}",
                    t.name
                );
            }
        }
        if t.name == "visca_zoom" {
            for action in ["tele", "wide"] {
                let mut drive = json!({"camera":"lectern","action":action,"duration_ms":100});
                assert!(validator.is_valid(&drive));
                drive["speed"] = json!({"level":"medium"});
                assert!(!validator.is_valid(&drive));
                drive["action"] = json!(format!("{action}_variable"));
                assert!(validator.is_valid(&drive));
            }
            assert!(!validator
                .is_valid(&json!({"camera":"lectern","action":"set_position","position":0x5000})));
            assert!(validator
                .is_valid(&json!({"camera":"custom","action":"set_position","position":0x5000})));
            assert!(!validator.is_valid(&json!({"camera":"lectern","action":"set_position","position":0,"wait":"admitted","timeout_ms":200})));
            assert!(!validator
                .is_valid(&json!({"camera":"other","action":"set_position","position":0})));
            assert_eq!(schema["required"], json!(["camera", "action"]));
        }
        if t.name == "visca_read" {
            let mut indexed = json!({"camera":"lectern","noun":"zoom","property":"normalized"});
            assert!(!validator.is_valid(&indexed));
            indexed["domain"] = json!("optical");
            assert!(validator.is_valid(&indexed));
            indexed["property"] = json!("position");
            assert!(!validator.is_valid(&indexed));
            let mut sony = json!({"camera":"wide","noun":"nd_filter","property":"position"});
            let key = wide["nouns"]["nd_filter"]["properties"]
                .as_object()
                .unwrap()
                .iter()
                .find(|(_, entry)| entry["automatic"] == true)
                .unwrap()
                .0;
            sony["property"] = json!(key);
            assert!(validator.is_valid(&sony));
            sony["camera"] = json!("lectern");
            assert!(!validator.is_valid(&sony));
        }
    }
    assert!(tools.len() <= 21);
    assert_eq!(
        resource(&client, "visca://cameras/lectern/capabilities").await,
        caps
    );
    let templates = client.list_all_resource_templates().await.unwrap();
    assert_eq!(templates[0].uri_template, "visca://cameras/{camera}/{noun}");
    let mut req = CompleteRequestParams::new(
        Reference::for_prompt("visca_preflight"),
        ArgumentInfo::new("property", "po"),
    );
    req.context = Some(CompletionContext::with_arguments(
        [
            ("camera".to_owned(), "lectern".to_owned()),
            ("noun".to_owned(), "zoom".to_owned()),
        ]
        .into(),
    ));
    assert_eq!(
        client.complete(req).await.unwrap().completion.values,
        ["position"]
    );
    let req = CompleteRequestParams::new(
        Reference::for_resource(&templates[0].uri_template),
        ArgumentInfo::new("camera", "w"),
    );
    assert_eq!(
        client.complete(req).await.unwrap().completion.values,
        ["wide"]
    );
    let skills = client.list_skills(None).await.unwrap();
    assert_eq!(skills.skills.len(), 1);
    let uri = &skills.skills[0].uri;
    let skill = client
        .get_skill(GetSkillRequestParams::new(uri))
        .await
        .unwrap();
    assert_eq!(skill.skill.frontmatter.name, "visca-workflow");
    let text = client
        .read_resource(ReadResourceRequestParams::new(uri))
        .await
        .unwrap();
    assert!(json!(text).to_string().contains("visca_read"));
    assert!(timeout(Duration::from_millis(20), listener.accept())
        .await
        .is_err());
    server.shutdown().await.unwrap();
}

#[tokio::test]
async fn expanding_a_uniform_fleet_only_extends_the_camera_selectors() {
    async fn catalog(count: usize) -> Value {
        let profile = ProfileId::PtzOpticsG2.spec().unwrap();
        let mut builder = ViscaServer::builder().access(Access::Control);
        let names: Vec<_> = (1..=count).map(|i| format!("camera_{i:02}")).collect();
        for (i, name) in names.iter().enumerate() {
            let config = lazy(profile.clone(), &format!("192.0.2.{}", i + 1));
            builder = builder.connection(config, [(name, CAMERA)]);
        }
        let server = builder.build().unwrap();
        let client = connect(server.clone(), Operator::default(), true).await;
        let mut tools = json!(client.list_all_tools().await.unwrap());
        for tool in tools.as_array_mut().unwrap() {
            if tool["name"] != "visca_cameras" {
                let cameras = tool["inputSchema"]["properties"]["camera"]["enum"].take();
                assert_eq!(cameras, json!(names), "{}", tool["name"]);
            }
        }
        server.shutdown().await.unwrap();
        tools
    }

    // Every tool, example, schema branch and annotation stays the same.
    assert_eq!(catalog(2).await, catalog(24).await);
}

#[tokio::test]
async fn validation_and_authorization_precede_selection_and_io() {
    let a = FakeCamera::silent();
    let b = FakeCamera::silent();
    let one = session(&a).await;
    let two = session(&b).await;
    let server = ViscaServer::builder()
        .camera("lectern", one.camera::<PtzOpticsG2>(CAMERA).unwrap())
        .camera("wide", two.camera::<AnyProfile>(CAMERA).unwrap())
        .access(Access::Control)
        .authorize(|ctx, name| match ctx.client_info().unwrap().name.as_str() {
            "viewer" if name == "wide" => Access::Hidden,
            "viewer" => Access::ReadOnly,
            _ => Access::Control,
        })
        .build()
        .unwrap();
    let operator = connect(server.clone(), Operator::default(), false).await;
    let viewer = connect(
        server.clone(),
        Operator {
            name: "viewer",
            ..Default::default()
        },
        true,
    )
    .await;
    let tools = viewer.list_all_tools().await.unwrap();
    assert!(tools
        .iter()
        .all(|t| t.annotations.as_ref().unwrap().read_only_hint == Some(true)));
    assert!(!json!(tools).to_string().contains("\"wide\""));
    let resources = viewer.list_all_resources().await.unwrap();
    assert!(resources.iter().all(|r| !r.uri.contains("/wide/")));
    let view = call(&viewer, "visca_capabilities", json!({"camera":"lectern"})).await;
    assert_eq!(view["nouns"]["zoom"]["actions"], json!({}));
    assert_eq!(view["motion"]["stop_axes"], json!([]));
    assert_eq!(
        call(&viewer, "visca_cameras", json!({})).await["cameras"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    for (tool, args) in [
        ("visca_read", json!({"noun":"zoom","property":"position"})),
        (
            "visca_read",
            json!({"camera":"wide","noun":"zoom","property":"position"}),
        ),
        (
            "visca_zoom",
            json!({"camera":"lectern","action":"set_position","position":4}),
        ),
        ("visca_stop_all", json!({"camera":"lectern"})),
    ] {
        error(&viewer, tool, args).await;
    }
    assert!(viewer
        .read_resource(ReadResourceRequestParams::new("visca://cameras/wide/zoom"))
        .await
        .is_err());
    assert!(operator
        .get_prompt(GetPromptRequestParams::new("visca_preflight"))
        .await
        .is_err());
    assert!(operator
        .get_prompt(
            GetPromptRequestParams::new("visca_shot_plan").with_arguments(
                json!({"camera":"lectern","position":"65535"})
                    .as_object()
                    .unwrap()
                    .clone()
            )
        )
        .await
        .is_err());
    for (tool, args) in [
        ("visca_cameras", json!({"camera":"lectern"})),
        ("visca_capabilities", json!({"camera":null})),
        (
            "visca_read",
            json!({"camera":"lectern","noun":"zoom","property":"normalized"}),
        ),
        (
            "visca_read",
            json!({"camera":"lectern","noun":"zoom","property":"position","position":0}),
        ),
        (
            "visca_read",
            json!({"camera":"lectern","noun":"raw","property":"frame"}),
        ),
        (
            "visca_zoom",
            json!({"camera":"lectern","action":"set_position","position":16385}),
        ),
        (
            "visca_zoom",
            json!({"camera":"lectern","action":"set_position","position":0,"wait":"admitted","timeout_ms":200}),
        ),
        (
            "visca_zoom",
            json!({"camera":"lectern","action":"set_position","position":0,"timeout_ms":null}),
        ),
        (
            "visca_zoom",
            json!({"camera":"lectern","action":"set_position","position":0,"host":"localhost"}),
        ),
        (
            "visca_zoom",
            json!({"camera":"lectern","action":"tele_variable","speed":{"level":"low","extra":12},"duration_ms":1}),
        ),
        ("visca_zoom", json!({"camera":"lectern","action":"tele"})),
        (
            "visca_zoom",
            json!({"camera":"lectern","action":"tele","duration_ms":10001}),
        ),
        (
            "visca_zoom",
            json!({"camera":"lectern","action":"stop","duration_ms":1}),
        ),
        (
            "visca_motion",
            json!({"camera":"wide","action":"is_moving","axes":["zoom","zoom"]}),
        ),
        (
            "visca_motion",
            json!({"camera":"wide","action":"is_moving","axes":[]}),
        ),
        (
            "visca_pan_tilt",
            json!({"camera":"wide","action":"absolute","position":{"pan":0,"tilt":null},"speed":{"level":"medium"}}),
        ),
        (
            "visca_pan_tilt",
            json!({"camera":"wide","action":"absolute","position":[0,0],"speed":{"level":"medium"}}),
        ),
        (
            "visca_pan_tilt",
            json!({"camera":"wide","action":"absolute","position":{"pan":0,"tilt":0},"speed":{"exact":[1,1]}}),
        ),
        (
            "visca_pan_tilt",
            json!({"camera":"wide","action":"absolute","position":{"pan":0,"tilt":0},"speed":{"exact":{"pan":1,"tilt":1,"zoom":1}}}),
        ),
        ("visca_stop_all", json!({})),
        ("visca_stop_all", json!({"camera":"*"})),
        (
            "visca_nd_filter",
            json!({"camera":"lectern","action":"set_mode","mode":"auto"}),
        ),
    ] {
        error(&operator, tool, args).await;
    }
    assert_eq!(a.writes(), Vec::<Vec<u8>>::new());
    assert!(b.writes().is_empty());
    server.shutdown().await.unwrap();
    one.close().await.unwrap();
    two.close().await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn unknown_tool_is_a_protocol_error_before_camera_selection() {
    let first = FakeCamera::silent();
    let second = FakeCamera::silent();
    let a = session(&first).await;
    let b = session(&second).await;
    let server = ViscaServer::builder()
        .camera("lectern", a.camera::<PtzOpticsG2>(CAMERA).unwrap())
        .camera("wide", b.camera::<PtzOpticsG2>(CAMERA).unwrap())
        .build()
        .unwrap();
    let client = connect(server.clone(), Operator::default(), true).await;
    let response = client
        .call_tool(request("visca_unknown_tool", json!({})))
        .await;
    server.shutdown().await.unwrap();
    a.close().await.unwrap();
    b.close().await.unwrap();
    assert!(first.writes().is_empty() && second.writes().is_empty());
    match response {
        Err(rmcp::service::ServiceError::McpError(err)) => {
            assert_eq!(err.code, ErrorCode::INVALID_PARAMS)
        }
        other => panic!("Unrecognized tool should return a protocol error, got {other:?}"),
    }
}

#[tokio::test(start_paused = true)]
async fn zoom_validation_reports_the_selected_cameras_limit() {
    let fake = FakeCamera::silent();
    let session = session(&fake).await;
    let server = server(&session);
    let client = connect(server.clone(), Operator::default(), true).await;
    let caps = call(&client, "visca_capabilities", json!({"noun":"zoom"})).await;
    let max = &caps["nouns"]["zoom"]["actions"]["set_position"]["arguments"]["position"]["maximum"];
    let reply = error(
        &client,
        "visca_zoom",
        json!({"action":"set_position","position":55555}),
    )
    .await;
    server.shutdown().await.unwrap();
    session.close().await.unwrap();
    assert!(fake.writes().is_empty());
    assert_eq!(max, 16384);
    assert_eq!(reply["error"]["field"], "position");
    assert_eq!(reply["error"]["unit"], "position_code");
    assert_eq!(reply["error"]["expected"]["minimum"], 0);
    assert_eq!(reply["error"]["expected"]["maximum"], *max);
    assert!(
        reply["error"].to_string().contains(&max.to_string()),
        "{reply}"
    );
}

#[tokio::test(start_paused = true)]
async fn fresh_zoom_values_conform_to_the_advertised_read_schema() {
    let fake = FakeCamera::new(|frame, reply| {
        assert_eq!(frame, READ_ZOOM);
        reply.reply([0x90, 0x50, 6, 0, 0, 0, 0xff]);
    });
    let session = session(&fake).await;
    let server = server(&session);
    let client = connect(server.clone(), Operator::default(), true).await;
    let caps = call(&client, "visca_capabilities", json!({"noun":"zoom"})).await;
    let reading = result(&client, "visca_read", read("lectern")).await;
    let data = reading.structured_content.unwrap();
    server.shutdown().await.unwrap();
    session.close().await.unwrap();
    assert_eq!(fake.writes(), [READ_ZOOM]);
    assert_eq!(data["status"], "fresh");
    assert_eq!(data["value"], 24576);
    assert_eq!(data["write_warning"]["allowed"]["maximum"], 16384);
    validate(
        &caps["nouns"]["zoom"]["properties"]["position"]["schema"],
        &data["value"],
    );
}
