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
    let custom = call(
        &client,
        "visca_capabilities",
        json!({"camera":"custom","group":"zoom","action":"set_position"}),
    )
    .await;
    assert_eq!(cameras["cameras"].as_array().unwrap().len(), 3);
    assert!(!cameras.to_string().contains("127.0.0.1"));
    assert_eq!(caps["status"], "unconnected");
    let zoom = call(
        &client,
        "visca_capabilities",
        json!({"camera":"lectern","group":"zoom"}),
    )
    .await;
    assert_eq!(
        caps["groups"]["zoom"]["actions"]["set_position"],
        "visca_set_zoom"
    );
    assert_eq!(zoom["group"], "zoom");
    assert!(zoom.get("groups").is_none() && zoom.get("motion").is_none());
    assert!(zoom.get("profile_info").is_none() && caps.get("profile_info").is_none());
    let motion = call(
        &client,
        "visca_capabilities",
        json!({"camera":"lectern","group":"motion"}),
    )
    .await;
    let profile = call(
        &client,
        "visca_capabilities",
        json!({"camera":"lectern","include_profile":true}),
    )
    .await;
    let info = resource(&client, caps["profile_uri"].as_str().unwrap()).await;
    assert!(info["facts"]["zoom"].is_object());
    assert_eq!(info, profile["profile_info"]);
    error(
        &client,
        "visca_capabilities",
        json!({"camera":"lectern","group":"nd_filter"}),
    )
    .await;
    assert_eq!(zoom["properties"]["position"]["schema"]["maximum"], 0x7fff);
    assert_eq!(
        caps["motion"]["stop_axes"],
        json!(["pan_tilt", "zoom", "focus"])
    );
    assert_eq!(
        motion["actions"]["wait_until_idle"]["input_schema"]["properties"]["timeout_ms"]["default"],
        5000
    );
    assert_eq!(
        zoom["actions"]["set_position"]["input_schema"]["properties"]["timeout_ms"]["default"],
        5000
    );
    assert_eq!(custom["profile"], "custom");
    assert_eq!(
        custom["actions"]["set_position"]["input_schema"]["properties"]["position"]["maximum"],
        0x7000
    );
    assert_eq!(wide["profile"], "sony_fr7");
    assert!(!wide["groups"]["nd_filter"].is_null());
    assert!(caps["groups"]["nd_filter"].is_null());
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
        assert!(
            !t.title.as_deref().unwrap_or_default().is_empty(),
            "{}",
            t.name
        );
        if t.name == "visca_drive_zoom" {
            assert!(output["properties"].get("halt_report").is_some());
            let duration = &output["properties"]["duration_ms"];
            assert_eq!(duration["minimum"], 1);
            assert_eq!(duration["maximum"], 10_000);
            assert!(output["properties"]["cleanup"]["enum"]
                .as_array()
                .unwrap()
                .iter()
                .any(|value| value == "zoom_stop"));
            for direction in ["in", "out"] {
                let mut drive = json!({"camera":"lectern","direction":direction,"duration_ms":100});
                assert!(validator.is_valid(&drive));
                drive["speed"] = json!({"level":"medium"});
                assert!(validator.is_valid(&drive));
                drive["duration_ms"] = json!(0);
                assert!(!validator.is_valid(&drive));
            }
            for key in ["camera", "direction", "speed", "duration_ms"] {
                assert!(schema["properties"].get(key).is_some(), "missing {key}");
            }
        }
        if t.name == "visca_set_zoom" {
            for field in ["operation", "settlement"] {
                assert!(output["properties"].get(field).is_some());
            }
            assert!(output["properties"].get("halt_report").is_none());
            assert!(!validator.is_valid(&json!({"camera":"lectern","position":0x5000})));
            assert!(validator.is_valid(&json!({"camera":"custom","position":0x5000})));
            assert!(!validator.is_valid(
                &json!({"camera":"lectern","position":0,"wait":"admitted","timeout_ms":200})
            ));
            assert!(!validator.is_valid(&json!({"camera":"other","position":0})));
            assert_eq!(schema["required"], json!(["camera", "position"]));
            for key in ["camera", "position", "wait", "timeout_ms"] {
                assert!(schema["properties"].get(key).is_some(), "missing {key}");
            }
            let exact = &zoom["actions"]["set_position"];
            assert_eq!(exact["tool"], t.name.as_ref());
            validate(&exact["input_schema"], &exact["example"]["arguments"]);
            validate(&schema, &exact["example"]["arguments"]);
            assert!(!jsonschema::is_valid(
                &exact["input_schema"],
                &json!({"camera":"lectern","position":4096,"wait":"admitted","timeout_ms":1})
            ));
        }
        if t.name == "visca_read" {
            let mut indexed = json!({"camera":"lectern","group":"zoom","property":"normalized"});
            assert!(!validator.is_valid(&indexed));
            indexed["domain"] = json!("optical");
            assert!(validator.is_valid(&indexed));
            indexed["property"] = json!("position");
            assert!(!validator.is_valid(&indexed));
            let mut sony = json!({"camera":"wide","group":"nd_filter","property":"position"});
            let key = &wide["groups"]["nd_filter"]["properties"][0];
            sony["property"] = key.clone();
            assert!(validator.is_valid(&sony));
            sony["camera"] = json!("lectern");
            assert!(!validator.is_valid(&sony));
        }
    }
    assert!(tools.len() <= 35);
    assert_eq!(
        resource(&client, "visca://cameras/lectern/capabilities").await,
        caps
    );
    let resources = client.list_all_resources().await.unwrap();
    assert!(resources
        .iter()
        .all(|r| r.title.is_some() && r.description.is_some()));
    let prompts = client.list_all_prompts().await.unwrap();
    assert!(prompts.iter().all(|p| p.title.is_some()
        && p.arguments
            .as_ref()
            .unwrap()
            .iter()
            .all(|a| a.title.is_some())));
    let mut positions = CompleteRequestParams::new(
        Reference::for_prompt("visca_shot_plan"),
        ArgumentInfo::new("position", ""),
    );
    positions.context = Some(CompletionContext::with_arguments(
        [("camera".to_owned(), "lectern".to_owned())].into(),
    ));
    let options = client.complete(positions).await.unwrap().completion.values;
    assert!(options.iter().any(|s| s == "16384"));
    assert!(options.iter().all(|s| s.parse::<u32>().unwrap() <= 16384));
    let templates = client.list_all_resource_templates().await.unwrap();
    assert!(templates[0].title.is_some() && templates[0].description.is_some());
    assert_eq!(
        templates[0].uri_template,
        "visca://cameras/{camera}/{group}"
    );
    let mut req = CompleteRequestParams::new(
        Reference::for_prompt("visca_preflight"),
        ArgumentInfo::new("property", "po"),
    );
    req.context = Some(CompletionContext::with_arguments(
        [
            ("camera".to_owned(), "lectern".to_owned()),
            ("group".to_owned(), "zoom".to_owned()),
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
    let SkillResources::Files(files) = &skill.skill.resources else {
        panic!("the built-in workflow has a static manifest");
    };
    let [file] = files.as_slice() else {
        panic!("expected a single workflow file");
    };
    assert_eq!(&file.uri, uri);
    let resource = client
        .read_resource(ReadResourceRequestParams::new(uri))
        .await
        .unwrap();
    let [ResourceContents::TextResourceContents { text, .. }] = resource.contents.as_slice() else {
        panic!("expected the workflow as Markdown text");
    };
    file.verify(text.as_bytes()).unwrap();
    assert!(text.contains("visca_read"));
    assert!(timeout(Duration::from_millis(20), listener.accept())
        .await
        .is_err());
    server.shutdown().await.unwrap();
}

#[tokio::test]
async fn custom_pan_limits_apply_the_profiles_endpoint_rounding() {
    let mut profile = json!(ProfileId::PtzOpticsG2.spec().unwrap());
    profile["capabilities"]["profile_id"] = Value::Null;
    let geometry = &mut profile["capabilities"]["pan_tilt"]["geometry"];
    geometry["pan_range"] = json!({"min":-101,"max":99});
    geometry["coordinates"]["pan_degrees_to_units"] = json!(10.0);
    geometry["coordinates"]["tilt_degrees_to_units"] = json!(16.0);
    geometry["endpoint_quantization"] = json!("whole_degrees");
    let cfg = lazy(serde_json::from_value(profile).unwrap(), "192.0.2.1");
    let server = ViscaServer::builder()
        .connection(cfg, [("custom", CAMERA)])
        .access(Access::Control)
        .build()
        .unwrap();
    let client = connect(server.clone(), Operator::default(), true).await;
    let caps = call(&client, "visca_capabilities", json!({"group":"pan_tilt"})).await;
    let fields = |action: &str| &caps["actions"][action]["input_schema"]["properties"];
    let position = &fields("set_position")["position"];
    let pan = &position["properties"]["pan"];
    assert_eq!(pan["minimum"], -10.0);
    assert_eq!(pan["maximum"], 10.0);
    assert_eq!(
        fields("set_limit")["limit"]["properties"]["position"],
        *position
    );
    assert_eq!(
        fields("offset")["offset"]["properties"]["pan"]["maximum"],
        20.0
    );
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
    let first = operator.list_tools(None).await.unwrap();
    for name in [
        "visca_cameras",
        "visca_capabilities",
        "visca_read",
        "visca_stop_all",
        "visca_set_zoom",
    ] {
        assert!(first.tools.iter().any(|t| t.name == name));
    }
    let cursor = first.next_cursor.expect("control has more tools");
    let page = Some(PaginatedRequestParams::default().with_cursor(Some(cursor)));
    assert!(operator.list_tools(page.clone()).await.is_ok());
    assert!(viewer.list_tools(page).await.is_err());
    let tools = viewer.list_all_tools().await.unwrap();
    assert!(tools
        .iter()
        .all(|t| t.annotations.as_ref().unwrap().read_only_hint == Some(true)));
    assert!(!json!(tools).to_string().contains("\"wide\""));
    let resources = viewer.list_all_resources().await.unwrap();
    assert!(resources.iter().all(|r| !r.uri.contains("/wide/")));
    let view = call(&viewer, "visca_capabilities", json!({"camera":"lectern"})).await;
    assert_eq!(view["groups"]["zoom"]["actions"], json!({}));
    assert_eq!(view["motion"]["stop_axes"], json!([]));
    assert_eq!(
        call(&viewer, "visca_cameras", json!({})).await["cameras"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    for (tool, args) in [
        ("visca_read", json!({"group":"zoom","property":"position"})),
        (
            "visca_read",
            json!({"camera":"wide","group":"zoom","property":"position"}),
        ),
        ("visca_set_zoom", json!({"camera":"lectern","position":4})),
        ("visca_stop_all", json!({"camera":"lectern"})),
    ] {
        error(&viewer, tool, args).await;
    }
    let unavailable = error(&viewer, "visca_zoom", json!({"camera":"lectern"})).await;
    assert!(unavailable["error"].get("expected").is_none());
    let missing = error(
        &viewer,
        "visca_read",
        json!({"camera":"lectern","group":"zoom"}),
    )
    .await;
    assert_eq!(missing["error"]["field"], "property");
    assert_eq!(
        missing["error"]["expected"]["enum"],
        view["groups"]["zoom"]["properties"]
    );
    let lookup = follow(&viewer, &missing["next_call"]).await;
    assert_eq!(lookup["properties"]["position"]["title"], "Zoom position");
    assert_eq!(lookup["actions"], json!({}));
    let mistyped = error(
        &operator,
        "visca_drive_zoom",
        json!({"camera":"lectern","direction":"up","duration_ms":250}),
    )
    .await;
    assert_eq!(mistyped["error"]["field"], "direction");
    assert_eq!(mistyped["error"]["expected"]["enum"], json!(["in", "out"]));
    let missing_group = error(
        &operator,
        "visca_read",
        json!({"camera":"lectern","property":"position"}),
    )
    .await;
    assert_eq!(missing_group["error"]["field"], "group");
    assert!(missing_group["error"]["expected"]["enum"]
        .as_array()
        .unwrap()
        .contains(&json!("zoom")));
    let missing_action = error(&operator, "visca_motion", json!({"camera":"lectern"})).await;
    assert_eq!(missing_action["error"]["field"], "action");
    assert_eq!(
        missing_action["error"]["expected"]["enum"],
        json!(["is_moving", "wait_until_idle"])
    );
    assert!(viewer
        .read_resource(ReadResourceRequestParams::new("visca://cameras/wide/zoom"))
        .await
        .is_err());
    assert!(operator
        .get_prompt(GetPromptRequestParams::new("visca_preflight"))
        .await
        .is_err());
    let rejected = plan(&operator, "65535").await;
    assert_eq!(rejected["within_range"], false);
    assert_eq!(rejected["requested_position"], 65535);
    assert_eq!(rejected["write_schema"]["maximum"], 16384);
    assert!(rejected.get("reading").is_none());
    assert!(operator
        .get_prompt(
            GetPromptRequestParams::new("visca_shot_plan").with_arguments(
                json!({"camera":"lectern","position":"near"})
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
            json!({"camera":"lectern","group":"zoom","property":"normalized"}),
        ),
        (
            "visca_read",
            json!({"camera":"lectern","group":"zoom","property":"position","position":0}),
        ),
        (
            "visca_read",
            json!({"camera":"lectern","group":"raw","property":"frame"}),
        ),
        (
            "visca_set_zoom",
            json!({"camera":"lectern","position":16385}),
        ),
        (
            "visca_set_zoom",
            json!({"camera":"lectern","position":0,"wait":"admitted","timeout_ms":200}),
        ),
        (
            "visca_set_zoom",
            json!({"camera":"lectern","position":0,"timeout_ms":null}),
        ),
        (
            "visca_set_zoom",
            json!({"camera":"lectern","position":0,"host":"localhost"}),
        ),
        (
            "visca_drive_zoom",
            json!({"camera":"lectern","direction":"in","speed":{"level":"low","extra":12},"duration_ms":1}),
        ),
        (
            "visca_drive_zoom",
            json!({"camera":"lectern","direction":"in"}),
        ),
        (
            "visca_drive_zoom",
            json!({"camera":"lectern","direction":"in","duration_ms":10001}),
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
            "visca_set_pan_tilt",
            json!({"camera":"wide","position":{"pan":0,"tilt":null},"speed":{"level":"medium"}}),
        ),
        (
            "visca_set_pan_tilt",
            json!({"camera":"wide","position":[0,0],"speed":{"level":"medium"}}),
        ),
        (
            "visca_set_pan_tilt",
            json!({"camera":"wide","position":{"pan":0,"tilt":0},"speed":{"exact":[1,1]}}),
        ),
        (
            "visca_set_pan_tilt",
            json!({"camera":"wide","position":{"pan":0,"tilt":0},"speed":{"exact":{"pan":1,"tilt":1,"zoom":1}}}),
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
    let caps = call(&client, "visca_capabilities", json!({"group":"zoom"})).await;
    let max = &caps["actions"]["set_position"]["input_schema"]["properties"]["position"]["maximum"];
    let reply = error(&client, "visca_set_zoom", json!({"position":55555})).await;
    assert_eq!(
        reply["next_call"],
        json!({"name":"visca_capabilities","arguments":{
            "camera":"lectern","group":"zoom","action":"set_position"
        }})
    );
    let correction = follow(&client, &reply["next_call"]).await;
    assert_eq!(
        correction["actions"]["set_position"],
        caps["actions"]["set_position"]
    );
    assert_eq!(correction["actions"].as_object().unwrap().len(), 1);
    assert_eq!(correction["properties"], json!({}));
    let save = call(
        &client,
        "visca_capabilities",
        json!({"group":"system","action":"save_settings"}),
    )
    .await;
    let save = &save["actions"]["save_settings"];
    assert_eq!(save["verification"]["source"], "unavailable");
    assert!(save["verification"].get("call").is_none());
    assert!(save["description"]
        .as_str()
        .unwrap()
        .contains("persistence"));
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

async fn plan(client: &Client, code: &str) -> Value {
    let prompt = client
        .get_prompt(
            GetPromptRequestParams::new("visca_shot_plan").with_arguments(
                json!({"camera":"lectern","position":code})
                    .as_object()
                    .unwrap()
                    .clone(),
            ),
        )
        .await
        .unwrap();
    let text = &prompt.messages[0].content.as_text().unwrap().text;
    serde_json::from_str(text.split_once('\n').unwrap().1).unwrap()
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
    let caps = call(&client, "visca_capabilities", json!({"group":"zoom"})).await;
    let reading = result(&client, "visca_read", read("lectern")).await;
    let data = reading.structured_content.unwrap();
    let shot = plan(&client, "4096").await;
    assert_eq!(shot["within_range"], true);
    assert_eq!(shot["can_control"], true);
    assert_eq!(shot["reading"], data);
    assert_eq!(
        shot["verification"],
        caps["actions"]["set_position"]["verification"]
    );
    assert_eq!(shot["write_schema"]["maximum"], 16384);
    assert_eq!(shot["read_schema"]["maximum"], 32767);
    assert_eq!(
        resource(&client, LECTERN).await["properties"]["position"],
        data
    );
    server.shutdown().await.unwrap();
    session.close().await.unwrap();
    assert_eq!(fake.writes(), [READ_ZOOM, READ_ZOOM, READ_ZOOM]);
    assert_eq!(data["status"], "fresh");
    assert_eq!(data["value"], 24576);
    assert_eq!(data["write_warning"]["allowed"]["maximum"], 16384);
    validate(&caps["properties"]["position"]["schema"], &data["value"]);
}
